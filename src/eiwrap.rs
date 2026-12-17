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
use rustix::time::{ClockId, clock_gettime};

use crate::protocol::InputCommand;

const MOUSE_LEFT_CODE: u32 = 0x110;

fn monotonic_micros() -> u64 {
    // this forsaken API specifically requires clock monotonic
    let ts = clock_gettime(ClockId::Monotonic);
    (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1_000
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EiDeviceState {
    active: bool,
    emulating: bool,
}

pub struct EiClient {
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

impl EiClient {
    pub async fn start_ei_client(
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

    fn get_device_with_capability(
        &self,
        cap: DeviceCapability,
    ) -> Option<&Device> {
        self.devices.iter().find_map(|(device, _)| {
            if device.has_capability(cap) {
                Some(device)
            } else {
                None
            }
        })
    }

    // the device names don't seem necessarily unique
    // maybe save keyboard and mouse with Arc?, but brute force for now
    pub fn get_keyboard_device(&self) -> Option<&Device> {
        self.get_device_with_capability(DeviceCapability::Keyboard)
    }

    pub fn get_pointer_device(&self) -> Option<&Device> {
        self.get_device_with_capability(DeviceCapability::Pointer)
    }

    pub fn get_pointer_click_device(&self) -> Option<&Device> {
        self.get_device_with_capability(DeviceCapability::Button)
    }

    pub fn get_scroll_device(&self) -> Option<&Device> {
        self.get_device_with_capability(DeviceCapability::Scroll)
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
                    DeviceCapability::Keyboard
                        | DeviceCapability::Pointer
                        | DeviceCapability::Button
                        | DeviceCapability::Scroll,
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

    pub fn handle_command(
        &mut self,
        cmd: &InputCommand,
    ) -> Result<(), Box<dyn std::error::Error>> {
        match cmd {
            InputCommand::PointerRelative(pr) => {
                if let Some(dev) = self.get_pointer_device() {
                    let ptr = dev.interface::<reis::ei::Pointer>().unwrap();
                    let serial = self.conn.serial();

                    ptr.motion_relative(pr.dx, pr.dy);
                    dev.device().frame(serial, monotonic_micros());

                    self.conn.flush()?;
                } else {
                    eprintln!("ignored cmd {:?}, no pointer device", cmd);
                }
            }
            InputCommand::PointerClick(_pc) => {
                if let Some(dev) = self.get_pointer_click_device() {
                    let button = dev.interface::<reis::ei::Button>().unwrap();
                    let serial = self.conn.serial();
                    let now_micros = monotonic_micros();

                    // TODO: handle right clicks maybe
                    button.button(
                        MOUSE_LEFT_CODE,
                        reis::ei::button::ButtonState::Press,
                    );
                    dev.device().frame(serial, now_micros);

                    // release 50 ms later
                    button.button(
                        MOUSE_LEFT_CODE,
                        reis::ei::button::ButtonState::Released,
                    );
                    dev.device().frame(serial, 50 * 1000);

                    self.conn.flush()?;
                } else {
                    eprintln!("ignored cmd {:?}, no pointer click device", cmd);
                }
            }
            InputCommand::Scroll(scroll_cmd) => {
                if let Some(dev) = self.get_scroll_device() {
                    let scroll = dev.interface::<reis::ei::Scroll>().unwrap();
                    let serial = self.conn.serial();
                    let now_micros = monotonic_micros();

                    scroll.scroll(0.0, scroll_cmd.dy);
                    dev.device().frame(serial, now_micros);

                    self.conn.flush()?;
                } else {
                    eprintln!("ignored cmd {:?}, no scroll device", cmd);
                }
            }
            _ => {
                eprintln!("cmd not supported: {:?}", cmd);
            }
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        Ok(self.conn.flush()?)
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

impl Drop for EiClient {
    fn drop(&mut self) {
        // TODO: other stuff maybe
        let _ = self.conn.flush();
        self.conn.connection().disconnect();
    }
}
