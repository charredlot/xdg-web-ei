use std::io;
use std::net::SocketAddr;

use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use tokio::sync::mpsc;

use crate::protocol;

pub async fn start_http(
    tx: tokio::sync::mpsc::Sender<protocol::InputCommand>,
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
