use std::io;

use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};

use crate::protocol::InputCommand;

const INDEX_HTML: &'static str = include_str!("../html/index.html");
const DRAG_CANVAS_JS: &'static str = include_str!("../html/dragCanvas.js");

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

async fn pointer_click_handler(
    State(tx): State<tokio::sync::mpsc::Sender<InputCommand>>,
    Json(payload): Json<InputCommand>,
) -> StatusCode {
    let cmd = match payload {
        InputCommand::PointerClick(cmd) => cmd,
        _ => {
            return StatusCode::BAD_REQUEST;
        }
    };
    match tx.send(InputCommand::PointerClick(cmd)).await {
        Ok(_) => StatusCode::OK,
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn index_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html")],
        INDEX_HTML,
    )
}

async fn drag_canvas_js_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/javascript")],
        DRAG_CANVAS_JS,
    )
}

pub async fn start_http(
    listen_addr: &std::net::SocketAddr,
    tx: tokio::sync::mpsc::Sender<InputCommand>,
) -> Result<impl Future<Output = io::Result<()>>, Box<dyn std::error::Error>> {
    let app = Router::new()
        .route("/", get(index_handler))
        .route("/dragCanvas.js", get(drag_canvas_js_handler))
        .route("/pointer/relative", post(pointer_relative_handler))
        .route("/pointer/click", post(pointer_click_handler))
        .with_state(tx);
    let listener = tokio::net::TcpListener::bind(listen_addr).await?;

    Ok(axum::serve(listener, app).into_future())
}
