use std::time::Duration;

use axum::extract::ws::WebSocket;
use futures_util::{SinkExt, StreamExt};
use tokio::{
    sync::mpsc,
    time::{Instant, timeout},
};

use super::{Commands, broker::Subscriber, receiver, sender};

/// Reported once per session so the supervisor can apply the heartbeat timeout across sessions.
pub(super) struct SessionEnd {
    /// When the session last received a valid application message, or when it
    /// started if none arrived.
    pub(super) last_message: Instant,
}

/// Runs reading and writing concurrently. The first side to finish ends the
/// session, and so does the broker stopping, even with no subscriptions.
pub(super) async fn handle(
    socket: WebSocket,
    broker: Subscriber,
    commands: &Commands,
    heartbeat_timeout: Duration,
    session_ends: mpsc::Sender<SessionEnd>,
) {
    let (mut write, read) = socket.split();
    let (changes, subscriptions) = mpsc::channel(16);
    // The connection itself is the first news from the frontend.
    let mut last_message = Instant::now();
    let result = tokio::select! {
        result = receiver::run(read, &broker, commands, changes, heartbeat_timeout, &mut last_message) => result,
        result = sender::run(&mut write, subscriptions) => result,
        () = broker.closed() => Ok(()),
    };
    // Report the end of the session before waiting on socket I/O.
    let _ = session_ends.send(SessionEnd { last_message }).await;
    if let Err(error) = result {
        tracing::warn!(%error, "WebSocket connection ended with an error");
    }
    let _ = timeout(Duration::from_secs(1), write.close()).await;
}
