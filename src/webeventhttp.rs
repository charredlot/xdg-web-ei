use std::io;

use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use axum_server::tls_rustls::RustlsConfig;
use rustls::{
    RootCertStore, ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::WebPkiClientVerifier,
};
use serde::de::DeserializeOwned;

use crate::protocol::{
    ICPointerClick, ICPointerRelative, ICScroll, InputCommand,
};

const INDEX_HTML: &'static str = include_str!("../html/index.html");
const DRAG_CANVAS_JS: &'static str = include_str!("../html/dragCanvas.js");

async fn handle_command<T>(
    State(tx): State<tokio::sync::mpsc::Sender<InputCommand>>,
    Json(cmd): Json<T>,
) -> StatusCode
where
    T: DeserializeOwned + Into<InputCommand>,
{
    match tx.send(cmd.into()).await {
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

// should've just used golang...what a disaster
pub fn setup_tls(
    server_cert_path: &str,
    server_key_path: &str,
    client_ca_cert_path: &str,
) -> Result<RustlsConfig, Box<dyn std::error::Error>> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from_pem_file(client_ca_cert_path)?)?;

    let client_verifier = WebPkiClientVerifier::builder_with_provider(
        roots.into(),
        rustls::crypto::aws_lc_rs::default_provider().into(),
    )
    .build()?;
    let mut config = ServerConfig::builder_with_provider(
        rustls::crypto::aws_lc_rs::default_provider().into(),
    )
    .with_safe_default_protocol_versions()?
    .with_client_cert_verifier(client_verifier)
    .with_single_cert(
        vec![CertificateDer::from_pem_file(server_cert_path)?],
        PrivateKeyDer::from_pem_file(server_key_path)?,
    )?;
    config.alpn_protocols = vec![b"h2".into(), b"http/1.1".into()];

    Ok(RustlsConfig::from_config(config.into()))
}

pub async fn start_http(
    listen_addr: &std::net::SocketAddr,
    server_cert_path: &str,
    server_key_path: &str,
    client_ca_cert_path: &str,
    tx: tokio::sync::mpsc::Sender<InputCommand>,
) -> Result<impl Future<Output = io::Result<()>>, Box<dyn std::error::Error>> {
    let app = Router::new()
        .route("/", get(index_handler))
        .route("/dragCanvas.js", get(drag_canvas_js_handler))
        .route(
            "/pointer/relative",
            post(handle_command::<ICPointerRelative>),
        )
        .route("/pointer/click", post(handle_command::<ICPointerClick>))
        .route("/scroll", post(handle_command::<ICScroll>))
        .with_state(tx);

    let tls_config =
        setup_tls(server_cert_path, server_key_path, client_ca_cert_path)?;
    let fut = axum_server::bind_rustls(*listen_addr, tls_config)
        .serve(app.into_make_service())
        .into_future();

    Ok(fut)
}
