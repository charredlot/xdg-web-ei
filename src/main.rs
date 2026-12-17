use std::fs::{self, OpenOptions};
use std::future::Future;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Duration;

use tokio::sync::mpsc;

mod eiwrap;
mod protocol;
mod webeventhttp;

async fn init_ei_and_loop(
    ei_client: &mut eiwrap::EiClient,
    http_server: impl Future<Output = io::Result<()>>,
    rx: &mut tokio::sync::mpsc::Receiver<protocol::InputCommand>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut flush_interval = tokio::time::interval(Duration::from_millis(2000));

    tokio::pin!(http_server);

    loop {
        tokio::select! {
            res = &mut http_server => {
                res?;
                break;
            }

            maybe_ei_event = ei_client.next_event() => {
                ei_client.handle_ei_event(maybe_ei_event).await?;
            }

            Some(cmd) = rx.recv() => {
                ei_client.handle_command(&cmd)?;
            }

            _ = flush_interval.tick() => {
                // seems like sometimes we need a flush until this is fixed
                // https://github.com/ids1024/reis/pull/35
                ei_client.flush()?;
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

    let addr = SocketAddr::from(([0, 0, 0, 0], 3000));
    println!("Listening {}", addr);
    let server = webeventhttp::start_http(
        &addr,
        "./server.crt",
        "./server.key",
        "./ca.crt",
        tx,
    )
    .await?;

    let (mut ei_client, restore_token) =
        eiwrap::EiClient::start_ei_client(read_restore_token().as_deref())
            .await?;
    if let Some(restore_token_str) = restore_token {
        write_restore_token(&restore_token_str)?;
    }

    let res = init_ei_and_loop(&mut ei_client, server, &mut rx).await;
    ei_client.async_cleanup().await?;

    res
}
