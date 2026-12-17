use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::future::{Future, IntoFuture};
use std::io::{self, Write};
use std::net::SocketAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use ashpd::desktop::{
    CreateSessionOptions, PersistMode, Session,
    remote_desktop::{
        ConnectToEISOptions, DeviceType, RemoteDesktop, SelectDevicesOptions,
        StartOptions,
    },
};
use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use futures_util::StreamExt;
use reis::{
    ei::{self},
    event::{
        Connection as ReisEventConnection, Device, DeviceCapability, EiEvent,
        Seat,
    },
    tokio::{EiConvertEventStream, EiEventStream},
};
use rustix::time::{ClockId, clock_gettime};
use serde::Deserialize;
use tokio::sync::mpsc;

fn monotonic_micros() -> u64 {
    let ts = clock_gettime(ClockId::Monotonic);
    (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1_000
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EiDeviceState {
    active: bool,
    emulating: bool,
}

#[derive(Debug)]
pub struct EiState {
    seats: HashSet<Seat>,
    devices: HashMap<Device, EiDeviceState>,
    last_serial: u32,
    sequence: u32,
}

impl EiState {
    pub fn new() -> Self {
        Self {
            seats: HashSet::new(),
            devices: HashMap::new(),
            last_serial: 0,
            sequence: 0,
        }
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
        ei_event: EiEvent,
        ei_context: &reis::ei::Context,
        ei_conn: &ReisEventConnection,
    ) -> io::Result<()> {
        println!("EI event: {:?}", ei_event);
        match ei_event {
            EiEvent::SeatAdded(seat_added) => {
                seat_added.seat.bind_capabilities(
                    DeviceCapability::Keyboard | DeviceCapability::Pointer,
                );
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
                    ei_conn.flush()?;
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
}

async fn init_ei_and_loop(
    ei_fd: std::os::fd::OwnedFd,
    http_server: impl Future<Output = io::Result<()>>,
    rx: &mut tokio::sync::mpsc::Receiver<InputCommand>,
) -> Result<(), Box<dyn std::error::Error>> {
    let stream = UnixStream::from(ei_fd);
    stream.set_nonblocking(true)?;

    let ei_context = ei::Context::new(stream)?;
    let (ei_conn, mut ei_events) = ei_context
        .handshake_tokio("webevent", ei::handshake::ContextType::Sender)
        .await?;

    let mut ei_state = EiState::new();

    let mut move_interval = tokio::time::interval(Duration::from_millis(500));

    tokio::pin!(http_server);

    loop {
        tokio::select! {
            res = &mut http_server => {
                res?;
                break;
            }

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

                ei_state.handle_ei_event(ei_event, &ei_context, &ei_conn).await?;
            }

            Some(cmd) = rx.recv() => {
                // ... handle pointer commands ...
            }

            _ = move_interval.tick() => {
                if let Some(dev) = ei_state.get_pointer_device() {
                    let ptr = dev.interface::<reis::ei::Pointer>().unwrap();
                    let serial = ei_conn.serial();

                    // Queue relative motion (dx, dy) and commit with a frame
                    ptr.motion_relative(50.0, 10.0);
                    dev.device().frame(serial, monotonic_micros());

                    ei_conn.flush()?;
                }
            }
        }
    }

    Ok(())
}

const RESTORE_TOKEN_FILENAME: &'static str = "/tmp/webevent_restore_token";

fn read_restore_token() -> io::Result<String> {
    fs::read_to_string(RESTORE_TOKEN_FILENAME)
}

fn write_restore_token(restore_token: &str) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(RESTORE_TOKEN_FILENAME)?;

    file.write_all(restore_token.as_bytes())?;
    println!("Saved restore_token to {}", RESTORE_TOKEN_FILENAME);
    Ok(())
}

// returns ei_fd
async fn connect_ei(
    proxy: &RemoteDesktop,
    session: &Session<RemoteDesktop>,
) -> Result<std::os::fd::OwnedFd, Box<dyn std::error::Error>> {
    let mut device_opts = SelectDevicesOptions::default()
        .set_devices(DeviceType::POINTER | DeviceType::KEYBOARD)
        .set_persist_mode(PersistMode::ExplicitlyRevoked);
    if let Ok(restore_token) = read_restore_token() {
        device_opts =
            device_opts.set_restore_token(Some(restore_token.as_str()));
    }

    proxy.select_devices(&session, device_opts).await?;
    let request = proxy.start(session, None, StartOptions::default()).await?;

    match request.response() {
        Ok(selected) => {
            println!("RemoteDesktop selected {:?}", selected.devices());
            if let Some(restore_token) = selected.restore_token() {
                write_restore_token(restore_token)?;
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

#[derive(Debug, Deserialize)]
pub struct InputCommand {
    input_type: String,
    dx: Option<f32>,
    dy: Option<f32>,
}

async fn start_http(
    tx: tokio::sync::mpsc::Sender<InputCommand>,
) -> Result<impl Future<Output = io::Result<()>>, Box<dyn std::error::Error>> {
    let app = Router::new();
    /*
            .route("/pointer/move", post(move_pointer_handler))
            .with_state(tx);
    */
    let addr = SocketAddr::from(([127, 0, 0, 1], 3000));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Listening {}", addr);

    Ok(axum::serve(listener, app).into_future())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (tx, mut rx) = mpsc::channel::<InputCommand>(256);

    let server = start_http(tx).await?;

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

    let res = init_ei_and_loop(ei_fd, server, &mut rx).await;
    session.close().await?;

    res
}
