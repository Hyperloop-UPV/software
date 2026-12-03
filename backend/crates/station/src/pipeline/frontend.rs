//! Tracks the `websocket ↔ front` connection state inside `pipeline`.
//!
//! `websocket` forwards session lifecycle transitions via [`FrontendEvent`],
//! and [`FrontendWatchdog`] decides when the loss of the last frontend client
//! becomes a fatal backend problem.

use std::time::Duration;

use tokio::time::Instant;

/// Frontend session lifecycle events sent by `websocket` to `pipeline`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontendEvent {
    /// A frontend WebSocket client connected.
    Connected,
    /// A frontend WebSocket client disconnected normally or dropped its socket.
    /// If it was the last active client, the reconnect grace window starts.
    Disconnected,
    /// A frontend WebSocket client timed out waiting for a heartbeat.
    /// If it was the last active client, the heartbeat timeout already
    /// satisfies the reconnect period, so it is fatal immediately.
    HeartbeatTimeout,
}

/// Tracks active frontend connections and the post-disconnect reconnect deadline.
#[derive(Debug)]
pub(super) struct FrontendWatchdog {
    grace_timeout: Duration,
    active_clients: usize,
    /// True once at least one frontend has connected (startup with 0 clients is not fatal).
    had_client: bool,
    /// Active reconnect deadline while waiting for a client to return after dropping to 0.
    reconnect_deadline: Option<Instant>,
    /// Ensures a fatal disconnect problem is reported at most once.
    reported_fatal: bool,
}

impl FrontendWatchdog {
    /// Creates a watchdog that allows `grace_timeout` for reconnection after
    /// the last frontend disconnects normally.
    pub(super) fn new(grace_timeout: Duration) -> Self {
        Self {
            grace_timeout,
            active_clients: 0,
            had_client: false,
            reconnect_deadline: None,
            reported_fatal: false,
        }
    }

    /// Returns the currently armed reconnect deadline, if any.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.reconnect_deadline
    }

    /// Processes a [`FrontendEvent`] at `now`.
    ///
    /// Returns `Some(reason)` when the event triggers an immediate fatal
    /// disconnect (e.g. heartbeat timeout on the last client).
    pub(super) fn on_event(&mut self, event: FrontendEvent, now: Instant) -> Option<&'static str> {
        match event {
            FrontendEvent::Connected => {
                self.active_clients = self.active_clients.saturating_add(1);
                self.had_client = true;
                // A returning client cancels any pending reconnect deadline.
                self.reconnect_deadline = None;
                None
            }
            FrontendEvent::Disconnected => {
                self.active_clients = self.active_clients.saturating_sub(1);
                if self.had_client && self.active_clients == 0 && !self.reported_fatal {
                    if self.grace_timeout.is_zero() {
                        self.reported_fatal = true;
                        return Some("all frontend connections lost");
                    }
                    self.reconnect_deadline = Some(now + self.grace_timeout);
                }
                None
            }
            FrontendEvent::HeartbeatTimeout => {
                self.active_clients = self.active_clients.saturating_sub(1);
                if self.had_client && self.active_clients == 0 && !self.reported_fatal {
                    // The heartbeat timeout already elapsed the disconnect window.
                    self.reconnect_deadline = None;
                    self.reported_fatal = true;
                    return Some("last frontend connection timed out on heartbeat");
                }
                None
            }
        }
    }

    /// Fires when [`Self::deadline`] elapses without any client reconnecting.
    pub(super) fn on_timeout(&mut self) -> Option<&'static str> {
        self.reconnect_deadline = None;
        if self.had_client && self.active_clients == 0 && !self.reported_fatal {
            self.reported_fatal = true;
            Some("all frontend connections lost (reconnect timeout expired)")
        } else {
            None
        }
    }
}