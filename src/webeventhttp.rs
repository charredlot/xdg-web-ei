use std::io;
use std::net::SocketAddr;

use axum::{Json, Router, extract::State, http::StatusCode, routing::post};

use crate::protocol::InputCommand;

async fn pointer_relative_handler(
    State(tx): State<tokio::sync::mpsc::Sender<InputCommand>>,
    Json(payload): Json<InputCommand>,
) -> StatusCode {
    let cmd = match payload {
        InputCommand::PointerRelative(cmd) => cmd,
        _ => {
            return StatusCode::BAD_REQUEST;
        }
    };
    match tx.send(InputCommand::PointerRelative(cmd)).await {
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

pub async fn start_http(
    tx: tokio::sync::mpsc::Sender<InputCommand>,
) -> Result<impl Future<Output = io::Result<()>>, Box<dyn std::error::Error>> {
    let app = Router::new()
        .route("/pointer/relative", post(pointer_relative_handler))
        .with_state(tx);
    let addr = SocketAddr::from(([127, 0, 0, 1], 3000));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Listening {}", addr);

    Ok(axum::serve(listener, app).into_future())
}
