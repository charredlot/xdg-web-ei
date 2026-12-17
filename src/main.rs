use std::fs::{self, OpenOptions};
use std::future::{Future, IntoFuture};
use std::io::{self, Write};
use std::net::SocketAddr;
use std::os::unix::fs::OpenOptionsExt;

use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use rustix::time::{ClockId, clock_gettime};
use serde::Deserialize;
use tokio::sync::mpsc;

mod eiwrap;

fn monotonic_micros() -> u64 {
    let ts = clock_gettime(ClockId::Monotonic);
    (ts.tv_sec as u64) * 1_000_000 + (ts.tv_nsec as u64) / 1_000
}

async fn init_ei_and_loop(
    ei_state: &mut eiwrap::EiState,
    http_server: impl Future<Output = io::Result<()>>,
    rx: &mut tokio::sync::mpsc::Receiver<InputCommand>,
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

    let (mut ei_state, restore_token) =
        eiwrap::EiState::new(read_restore_token().as_deref()).await?;
    if let Some(restore_token_str) = restore_token {
        write_restore_token(&restore_token_str)?;
    }

    let res = init_ei_and_loop(&mut ei_state, server, &mut rx).await;
    ei_state.async_cleanup().await?;

    res
}
