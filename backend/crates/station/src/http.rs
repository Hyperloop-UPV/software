//! Station HTTP API: ADJ catalogs and incoming WebSocket connections.
//!
//! This module only negotiates WebSocket upgrades and hands sockets to a
//! channel. Message handling and client management belong to the future
//! WebSocket module, which will own the channel's receiver.

use std::io;

use axum::extract::ws::WebSocket;
use software_core::adj::Adj;
use tokio::{net::TcpListener, sync::mpsc};

use crate::http::server::setup_router;

mod handlers;
mod server;

/// Serves the ADJ catalogs and the WebSocket upgrade endpoint.
pub async fn serve(
    listener: TcpListener,
    adj: &Adj,
    ws: Option<mpsc::Sender<WebSocket>>,
) -> io::Result<()> {
    axum::serve(listener, setup_router(adj, ws)?).await
}

/// HTTP catalogs plus the deliberately small logging test page. Production
/// callers can continue using `serve` without exposing this test-only route.
pub async fn serve_logging_test(
    listener: TcpListener,
    adj: &Adj,
    ws: mpsc::Sender<WebSocket>,
) -> io::Result<()> {
    let router = setup_router(adj, Some(ws))?.route(
        "/logging-test",
        axum::routing::get(|| async { axum::response::Html(include_str!("logging-test.html")) }),
    );
    axum::serve(listener, router).await
}
