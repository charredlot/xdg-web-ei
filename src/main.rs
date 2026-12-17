use std::fs::{self, OpenOptions};
use std::future::Future;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;

use rustix::time::{ClockId, clock_gettime};
use tokio::sync::mpsc;

mod eiwrap;
mod protocol;
mod webeventhttp;

fn monotonic_micros() -> u64 {
    let ts = clock_gettime(ClockId::Monotonic);
    (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1_000
}

async fn init_ei_and_loop(
    ei_state: &mut eiwrap::EiState,
    http_server: impl Future<Output = io::Result<()>>,
    rx: &mut tokio::sync::mpsc::Receiver<protocol::InputCommand>,
) -> Result<(), Box<dyn std::error::Error>> {
    tokio::pin!(http_server);

    loop {
        tokio::select! {
            res = &mut http_server => {
                res?;
                break;
            }

            maybe_ei_event = ei_state.next_event() => {
                ei_state.handle_ei_event(maybe_ei_event).await?;
            }

            Some(cmd) = rx.recv() => {
                // ... handle pointer commands ...
            }
        }
    }

    Ok(())
}

const RESTORE_TOKEN_FILENAME: &'static str = "/tmp/webevent_restore_token";

fn read_restore_token() -> Option<String> {
    fs::read_to_string(RESTORE_TOKEN_FILENAME).ok()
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

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (tx, mut rx) = mpsc::channel::<protocol::InputCommand>(256);

    let server = webeventhttp::start_http(tx).await?;

    let (mut ei_state, restore_token) =
        eiwrap::EiState::new(read_restore_token().as_deref()).await?;
    if let Some(restore_token_str) = restore_token {
        write_restore_token(&restore_token_str)?;
    }

    let res = init_ei_and_loop(&mut ei_state, server, &mut rx).await;
    ei_state.async_cleanup().await?;

    res
}
