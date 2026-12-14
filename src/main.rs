use std::collections::{HashMap, HashSet};
use std::io;
use std::os::unix::net::UnixStream;

use ashpd::desktop::{
    CreateSessionOptions, PersistMode, Session,
    remote_desktop::{
        ConnectToEISOptions, DeviceType, RemoteDesktop, SelectDevicesOptions,
        StartOptions,
    },
};
use futures_util::StreamExt;
use reis::{
    ei::{self},
    event::{
        Connection as ReisEventConnection, Device, DeviceCapability, EiEvent,
        Seat,
    },
    tokio::{EiConvertEventStream, EiEventStream},
};
//use tokio::{
//	sync::mpsc,
//};

#[derive(Clone, Copy, Debug, Default)]
pub struct EiDeviceState {
    resumed: bool,
}

#[derive(Debug)]
pub struct EiState {
    seats: HashSet<Seat>,
    devices: HashMap<Device, EiDeviceState>,
}

impl EiState {
    pub fn new() -> Self {
        Self {
            seats: HashSet::new(),
            devices: HashMap::new(),
        }
    }

    pub async fn handle_ei_event(
        &mut self,
        ei_event: EiEvent,
        ei_conn: &ReisEventConnection,
    ) -> io::Result<()> {
        println!("EI event: {:?}", ei_event);
        match ei_event {
            EiEvent::SeatAdded(seat_added) => {
                seat_added.seat.bind_capabilities(
                    DeviceCapability::Keyboard | DeviceCapability::Pointer,
                );
                // flush the capability binding
                ei_conn.flush()?;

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
            EiEvent::DeviceResumed(dev_resumed) => {
				
			}
            _ => {}
        }

        Ok(())
    }
}

async fn init_ei_and_loop(
    ei_fd: std::os::fd::OwnedFd,
) -> Result<(), Box<dyn std::error::Error>> {
    let stream = UnixStream::from(ei_fd);
    stream.set_nonblocking(true)?;

    let ei_context = ei::Context::new(stream)?;
    let (ei_conn, mut ei_events) = ei_context
        .handshake_tokio("webevent", ei::handshake::ContextType::Sender)
        .await?;

    let mut ei_state = EiState::new();

    loop {
        tokio::select! {
            maybe_ei_event = ei_events.next() => {
                let Some(ei_event_res) = maybe_ei_event else {
                    eprintln!("None ei_event, EI server disconnected");
                    // TODO: cleanup device too
                    ei_conn.connection().disconnect();
                    break;
                };
                let ei_event = match ei_event_res {
                    Ok(ei_event) => ei_event,
                    Err(err) => {
                        eprintln!("EI error {:?}", err);
                        // TODO: cleanup device too
                        ei_conn.connection().disconnect();
                        return Err(Box::new(err));
                    }
                };

                ei_state.handle_ei_event(ei_event, &ei_conn).await?;
            }
        }
    }

    Ok(())
}

// returns ei_fd
async fn connect_ei(
    proxy: &RemoteDesktop,
    session: &Session<RemoteDesktop>,
) -> Result<std::os::fd::OwnedFd, Box<dyn std::error::Error>> {
    let device_opts = SelectDevicesOptions::default()
        .set_devices(DeviceType::POINTER | DeviceType::KEYBOARD)
        .set_persist_mode(PersistMode::ExplicitlyRevoked);
    proxy.select_devices(&session, device_opts).await?;
    let request = proxy.start(session, None, StartOptions::default()).await?;

    match request.response() {
        Ok(selected) => {
            println!("RemoteDesktop selected {:?}", selected.devices());
            if let Some(restore_token) = selected.restore_token() {
                println!("TODO: save restore_token {} to file", restore_token);
            } else {
                println!(
                    "No RemoteDesktop restore_token, user did not check \"Remember this selection\""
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

    Ok(ei_fd)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let proxy = RemoteDesktop::new().await?;
    let session = proxy
        .create_session(CreateSessionOptions::default())
        .await?;

    let ei_fd = match connect_ei(&proxy, &session).await {
        Ok(ei_fd) => ei_fd,
        Err(err) => {
            eprintln!("Init RemoteDesktop proxy error: {}", err);
            return Err(err.into());
        }
    };

    let res = init_ei_and_loop(ei_fd).await;
    session.close().await?;

    res
}
