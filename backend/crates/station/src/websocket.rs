//! Connects upgraded HTTP sockets to station's broker and command queues.
//!
//! Each connection has a reader that accepts subscriptions and commands and a
//! writer that turns the subscribed broker updates into JSON messages.

use std::time::Duration;

use super::payload::{LoggerEnable, LoggerVariables};
use axum::extract::ws::WebSocket;
use serde::{Deserialize, Serialize};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until},
};

use self::broker::Subscriber;
use self::handler::SessionEnd;
pub(crate) use self::order::OrderForwarder;

pub mod broker;
mod error;
mod handler;
mod order;
mod receiver;
mod sender;

/// Longest time without a valid application message from any frontend before
/// `run` returns `FrontendDisconnected`.
pub const DEFAULT_HEARTBEAT_TIMEOUT: Duration = Duration::from_millis(100);

const CONNECTION_UPDATE: &str = "connection/update";
const STATE_ORDERS: &str = "order/stateOrders";
const LOGGER_ENABLE: &str = "logger/enable";
const LOGGER_RESPONSE: &str = "logger/response";
const LOGGER_VARIABLES: &str = "logger/variables";
const DATA_UPDATE: &str = "podData/update";
const MESSAGE_UPDATE: &str = "message/update";
const PROTECTION_UPDATE: &str = "protection/update";
const ORDER_SEND: &str = "order/send";
const HEARTBEAT: &str = "connection/heartbeat";

/// Requests queued for the logger. The logger publishes its applied state separately.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LoggerCommand {
    Enable(LoggerEnable),
    Variables(LoggerVariables),
}

/// Destinations for requests received over WebSocket.
#[derive(Debug, Clone, Default)]
pub struct Commands {
    /// Validates frontend orders before queuing them for the vehicle.
    pub(crate) orders: Option<OrderForwarder>,
    /// Queues recording and variable selection requests for the logger.
    pub(crate) logger: Option<mpsc::Sender<LoggerCommand>>,
}

/// Topics a frontend can subscribe to. Commands and heartbeats are routed by the reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Topic {
    Connections,
    StateOrders,
    Logger,
    Data,
    Messages,
    Protections,
}

impl Topic {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            CONNECTION_UPDATE => Some(Self::Connections),
            STATE_ORDERS => Some(Self::StateOrders),
            LOGGER_RESPONSE => Some(Self::Logger),
            DATA_UPDATE => Some(Self::Data),
            MESSAGE_UPDATE => Some(Self::Messages),
            PROTECTION_UPDATE => Some(Self::Protections),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Connections => CONNECTION_UPDATE,
            Self::StateOrders => STATE_ORDERS,
            Self::Logger => LOGGER_RESPONSE,
            Self::Data => DATA_UPDATE,
            Self::Messages => MESSAGE_UPDATE,
            Self::Protections => PROTECTION_UPDATE,
        }
    }
}

/// JSON envelope shared with the frontend.
#[derive(Debug, Serialize, Deserialize)]
pub struct WsMessage {
    /// Wire name used to route the message, such as `connection/update`.
    pub topic: String,
    /// Topic-specific JSON payload.
    pub payload: serde_json::Value,
}

/// No frontend sent a valid application message within the heartbeat timeout.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("lost connection to the last frontend")]
pub struct FrontendDisconnected;

/// Runs one task per upgraded socket so a slow client stays isolated.
///
/// Returns `FrontendDisconnected` once every session has ended and
/// `heartbeat_timeout` has passed since the last valid application message
/// of any of them. A frontend that reconnects within that period cancels it.
/// There is no deadline before the first frontend connects.
///
/// Returns `Ok(())` when the broker stops, which is how station shuts down:
/// every session closes its socket, and `run` waits for them before
/// returning. Closing the HTTP handoff channel only stops accepting sockets;
/// open sessions and the heartbeat timeout carry on.
///
/// `run` traces `FrontendDisconnected` as an error and returns it as soon as the
/// deadline passes, without waiting for sockets to close. The caller should
/// report it to `event` when station wires the two modules together.
pub async fn run(
    mut connections: mpsc::Receiver<WebSocket>,
    broker: Subscriber,
    commands: Commands,
    heartbeat_timeout: Duration,
) -> Result<(), FrontendDisconnected> {
    let (session_ends, mut ended) = mpsc::channel(16);
    let mut sessions = FrontendSessions::default();
    let mut accepting = true;

    loop {
        tokio::select! {
            biased;
            // Stopping takes priority: the deadline no longer matters once station shuts down.
            () = broker.closed() => {
                tracing::info!(active = sessions.active, "broker stopped, closing WebSocket sessions");
                break;
            }
            _ = async {
                if let Some(deadline) = sessions.deadline {
                    sleep_until(deadline).await;
                }
            }, if sessions.deadline.is_some() => {
                tracing::error!(timeout = ?heartbeat_timeout, "{FrontendDisconnected}: no message within the heartbeat timeout");
                // TODO(event): nothing sends the fault yet. Once `station::event`
                // is in this branch, take a clone of `channels.problems` and,
                // right here, send it
                // `Problem::now(ProblemKind::Fatal, None, <the message above>)`.
                // `event` then sends the fault to every board, shows the problem
                // on the front and stops the backend.
                return Err(FrontendDisconnected);
            }
            socket = connections.recv(), if accepting => {
                let Some(socket) = socket else {
                    accepting = false;
                    continue;
                };
                sessions.connected();
                tracing::info!(active = sessions.active, "frontend connected");
                let broker = broker.clone();
                let commands = commands.clone();
                let session_ends = session_ends.clone();
                tokio::spawn(async move {
                    handler::handle(socket, broker, &commands, heartbeat_timeout, session_ends).await;
                });
            }
            Some(end) = ended.recv() => {
                sessions.ended(end, heartbeat_timeout);
                tracing::info!(active = sessions.active, "frontend session ended");
            }
        }
    }

    // New upgrades get 503 from now on. Each session sees the broker stop and
    // closes its socket; the queue ends once every handler has finished.
    drop(connections);
    drop(session_ends);
    while ended.recv().await.is_some() {}
    Ok(())
}

/// Tracks the active frontend sessions and the deadline after the last one ends.
#[derive(Default)]
struct FrontendSessions {
    /// Sessions accepted by the supervisor whose handlers have yet to report an end.
    active: usize,
    /// Latest application message reported by any ended session.
    last_message: Option<Instant>,
    /// Set after the last session ends and cleared on reconnect. A session that
    /// timed out leaves a deadline that has already passed.
    deadline: Option<Instant>,
}

impl FrontendSessions {
    fn connected(&mut self) {
        self.active += 1;
        self.deadline = None;
    }

    fn ended(&mut self, end: SessionEnd, heartbeat_timeout: Duration) {
        self.active -= 1;
        // A session that ended earlier may have heard from its frontend more recently.
        self.last_message = self.last_message.max(Some(end.last_message));
        if self.active == 0 {
            self.deadline = self.last_message.map(|at| at + heartbeat_timeout);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_cancels_the_deadline_after_the_last_session_ends() {
        let mut sessions = FrontendSessions::default();
        let at = Instant::now();

        assert_eq!(sessions.deadline, None);
        sessions.connected();
        sessions.connected();
        sessions.ended(SessionEnd { last_message: at }, DEFAULT_HEARTBEAT_TIMEOUT);
        assert_eq!(sessions.deadline, None);
        sessions.ended(SessionEnd { last_message: at }, DEFAULT_HEARTBEAT_TIMEOUT);
        assert_eq!(sessions.deadline, Some(at + DEFAULT_HEARTBEAT_TIMEOUT));

        sessions.connected();
        assert_eq!(sessions.deadline, None);
    }

    #[test]
    fn the_deadline_counts_from_the_latest_message_of_any_session() {
        let mut sessions = FrontendSessions::default();
        let quiet = Instant::now();
        let recent = quiet + Duration::from_millis(50);
        sessions.connected();
        sessions.connected();

        // The session that ends first heard from its frontend more recently.
        sessions.ended(
            SessionEnd {
                last_message: recent,
            },
            DEFAULT_HEARTBEAT_TIMEOUT,
        );
        sessions.ended(
            SessionEnd {
                last_message: quiet,
            },
            DEFAULT_HEARTBEAT_TIMEOUT,
        );
        assert_eq!(sessions.deadline, Some(recent + DEFAULT_HEARTBEAT_TIMEOUT));
    }
}
