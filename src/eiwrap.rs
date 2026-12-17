use std::collections::{HashMap, HashSet};
use std::os::unix::net::UnixStream;

use ashpd::desktop::{
    CreateSessionOptions, PersistMode, Session,
    remote_desktop::{
        ConnectToEISOptions, DeviceType, RemoteDesktop, SelectDevicesOptions,
        StartOptions,
    },
};
use futures_util::stream::{Next, StreamExt};
use reis::{
    ei,
    event::{
        Connection as ReisEventConnection, Device, DeviceCapability, EiEvent,
        Seat,
    },
    tokio::EiConvertEventStream,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct EiDeviceState {
    active: bool,
    emulating: bool,
}

pub struct EiState {
    session: ashpd::desktop::Session<RemoteDesktop>,
    _context: reis::ei::Context,
    conn: ReisEventConnection,

    pub events: EiConvertEventStream,

    seats: HashSet<Seat>,
    devices: HashMap<Device, EiDeviceState>,
    last_serial: u32,
    sequence: u32,
}

async fn connect_ei(
    proxy: &RemoteDesktop,
    session: &Session<RemoteDesktop>,
    restore_token: Option<&str>,
) -> Result<(std::os::fd::OwnedFd, Option<String>), Box<dyn std::error::Error>>
{
    let device_opts = SelectDevicesOptions::default()
        .set_devices(DeviceType::POINTER | DeviceType::KEYBOARD)
        .set_persist_mode(PersistMode::ExplicitlyRevoked)
        .set_restore_token(restore_token);

    proxy.select_devices(&session, device_opts).await?;
    let request = proxy.start(session, None, StartOptions::default()).await?;

    let mut restore_token_ret = None;

    match request.response() {
        Ok(selected) => {
            println!("RemoteDesktop selected {:?}", selected.devices());
            if let Some(restore_token) = selected.restore_token() {
                restore_token_ret = Some(restore_token.to_owned());
            } else {
                println!(
                    "WARN: No RemoteDesktop restore_token, user did not check \"Remember this selection\""
                );
            }
        }
        Err(err) => {
            return Err(err.into());
        }
    }

    let ei_fd = proxy
        .connect_to_eis(session, ConnectToEISOptions::default())
        .await?;

    Ok((ei_fd, restore_token_ret))
}

impl EiState {
    pub async fn new(
        restore_token: Option<&str>,
    ) -> Result<(Self, Option<String>), Box<dyn std::error::Error>> {
        let proxy = RemoteDesktop::new().await?;
        let session = proxy
            .create_session(CreateSessionOptions::default())
            .await?;

        let (ei_fd, new_restore_token) =
            connect_ei(&proxy, &session, restore_token).await?;

        let stream = UnixStream::from(ei_fd);
        stream.set_nonblocking(true)?;

        let ei_context = ei::Context::new(stream)?;
        let (ei_conn, ei_events) = ei_context
            .handshake_tokio("webevent", ei::handshake::ContextType::Sender)
            .await?;

        Ok((
            Self {
                session: session,
                _context: ei_context,
                conn: ei_conn,
                events: ei_events,
                seats: HashSet::new(),
                devices: HashMap::new(),
                last_serial: 0,
                sequence: 0,
            },
            new_restore_token,
        ))
    }

    // the device names don't seem necessarily unique
    // maybe save keyboard and mouse with Arc?, but brute force for now
    pub fn get_keyboard_device(&self) -> Option<&Device> {
        self.devices.iter().find_map(|(device, _)| {
            if device.has_capability(DeviceCapability::Keyboard) {
                Some(device)
            } else {
                None
            }
        })
    }

    pub fn get_pointer_device(&self) -> Option<&Device> {
        self.devices.iter().find_map(|(device, _)| {
            if device.has_capability(DeviceCapability::Pointer) {
                Some(device)
            } else {
                None
            }
        })
    }

    pub async fn handle_ei_event(
        &mut self,
        maybe_ei_event: Option<Result<EiEvent, reis::Error>>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let Some(ei_event_res) = maybe_ei_event else {
            let s = String::from("None ei_event, EI server disconnected");
            eprintln!("{}", s);
            return Err(s.into());
        };
        let ei_event = match ei_event_res {
            Ok(ei_event) => ei_event,
            Err(err) => {
                eprintln!("EI error {:?}", err);
                return Err(Box::new(err));
            }
        };

        println!("EI event: {:?}", ei_event);
        match ei_event {
            EiEvent::SeatAdded(seat_added) => {
                seat_added.seat.bind_capabilities(
                    DeviceCapability::Keyboard | DeviceCapability::Pointer,
                );
                self.conn.flush()?;

                if let Some(old_seat) = self.seats.replace(seat_added.seat) {
                    println!("WARN: seat already existed: {:?}", old_seat);
                }
            }
            EiEvent::SeatRemoved(seat_removed) => {
                // TODO: remove related devices or anything needed?
                if !self.seats.remove(&seat_removed.seat) {
                    println!(
                        "WARN: unknown seat removed: {:?}",
                        seat_removed.seat
                    );
                }
            }
            EiEvent::DeviceAdded(dev_added) => {
                // devices should get a globally unique id that's used in the hash
                self.devices
                    .insert(dev_added.device, EiDeviceState::default());
            }
            EiEvent::DeviceRemoved(dev_removed) => {
                if self.devices.remove(&dev_removed.device).is_none() {
                    println!(
                        "WARN: unknown device removed: {:?}",
                        dev_removed.device
                    );
                }
            }
            EiEvent::DeviceResumed(dev_resumed) => {
                if let Some(device_state) =
                    self.devices.get_mut(&dev_resumed.device)
                {
                    device_state.active = true;

                    // device resumption happens once after adding, that's
                    // when we can start sending events. we don't need to
                    // do start_emulating after a pause -> resume (?)
                    self.last_serial = dev_resumed.serial;
                    self.sequence = self.sequence.wrapping_add(1);

                    dev_resumed
                        .device
                        .device()
                        .start_emulating(self.last_serial, self.sequence);
                    self.conn.flush()?;
                    device_state.emulating = true;
                } else {
                    println!(
                        "WARN: unknown device resumed: {:?}",
                        dev_resumed.device
                    );
                }
            }
            EiEvent::DevicePaused(dev_paused) => {
                if let Some(device_state) =
                    self.devices.get_mut(&dev_paused.device)
                {
                    device_state.active = false;

                    self.last_serial = dev_paused.serial;
                } else {
                    println!(
                        "WARN: unknown device paused: {:?}",
                        dev_paused.device
                    );
                }
            }
            _ => {}
        }

        Ok(())
    }

    pub fn next_event(&mut self) -> Next<'_, EiConvertEventStream> {
        self.events.next()
    }

    pub async fn async_cleanup(
        &mut self,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.session.close().await?;
        Ok(())
    }
}

impl Drop for EiState {
    fn drop(&mut self) {
        // TODO: other stuff maybe
        let _ = self.conn.flush();
        self.conn.connection().disconnect();
    }
}
