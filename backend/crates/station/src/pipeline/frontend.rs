//! Tracks `websocket ↔ front` session liveness and keep-alives (`connection/heartbeat`).
//!
//! `websocket` forwards session lifecycle transitions and keep-alive signals via
//! [`FrontendEvent`], and [`FrontendWatchdog`] owns both the per-session
//! heartbeat timer and the post-disconnect reconnect grace timer.

use std::collections::HashMap;
use std::time::Duration;

use tokio::time::Instant;

/// Frontend session events forwarded from `websocket` to `pipeline`.
///
/// Each active WebSocket connection is identified by a unique session ID (`u64`)
/// so a silently dead tab expires on its own without blocking disconnect detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontendEvent {
    /// A frontend WebSocket client connected.
    Connected(u64),
    /// A keep-alive (`connection/heartbeat`) arrived from this frontend session.
    Heartbeat(u64),
    /// A frontend WebSocket client disconnected. If it was the last live
    /// session, the reconnect grace window starts.
    Disconnected(u64),
}

/// Tracks active frontend sessions, their keep-alive deadlines, and the
/// post-disconnect reconnect deadline.
#[derive(Debug)]
pub(super) struct FrontendWatchdog {
    heartbeat_timeout: Duration,
    grace_timeout: Duration,
    /// Active sessions mapped to the instant their keep-alive expires.
    sessions: HashMap<u64, Instant>,
    /// True once at least one frontend has connected (startup with 0 clients is not fatal).
    had_client: bool,
    /// Armed while waiting for a client to reconnect after all sessions closed cleanly.
    reconnect_deadline: Option<Instant>,
    /// Ensures a fatal disconnect problem is reported at most once.
    reported_fatal: bool,
}

impl FrontendWatchdog {
    /// Creates a watchdog with separate keep-alive and post-disconnect grace timeouts.
    pub(super) fn new(heartbeat_timeout: Duration, grace_timeout: Duration) -> Self {
        Self {
            heartbeat_timeout,
            grace_timeout,
            sessions: HashMap::new(),
            had_client: false,
            reconnect_deadline: None,
            reported_fatal: false,
        }
    }

    /// Returns the next timer deadline that `run_loop` should wake up for:
    /// either the reconnect grace deadline or the earliest session heartbeat expiry.
    pub(super) fn deadline(&self) -> Option<Instant> {
        if self.reported_fatal {
            return None;
        }
        self.reconnect_deadline
            .or_else(|| self.sessions.values().copied().min())
    }

    /// Processes a [`FrontendEvent`] at `now`.
    ///
    /// Returns `Some(reason)` only when a zero-duration grace timeout makes a
    /// disconnect fatal immediately.
    pub(super) fn on_event(&mut self, event: FrontendEvent, now: Instant) -> Option<&'static str> {
        match event {
            FrontendEvent::Connected(id) | FrontendEvent::Heartbeat(id) => {
                self.sessions.insert(id, now + self.heartbeat_timeout);
                self.had_client = true;
                // A live or returning client cancels any pending reconnect deadline.
                self.reconnect_deadline = None;
                None
            }
            FrontendEvent::Disconnected(id) => {
                self.sessions.remove(&id);
                if self.had_client && self.sessions.is_empty() && !self.reported_fatal {
                    if self.grace_timeout.is_zero() {
                        self.reported_fatal = true;
                        return Some("all frontend connections lost");
                    }
                    self.reconnect_deadline = Some(now + self.grace_timeout);
                }
                None
            }
        }
    }

    /// Processes an elapsed timer at `now`, expiring stale heartbeats and
    /// checking the reconnect grace deadline.
    pub(super) fn on_timeout(&mut self, now: Instant) -> Option<&'static str> {
        if self.reported_fatal {
            return None;
        }

        if let Some(deadline) = self.reconnect_deadline
            && now >= deadline
        {
            self.reconnect_deadline = None;
            if self.had_client && self.sessions.is_empty() {
                self.reported_fatal = true;
                return Some("all frontend connections lost (reconnect timeout expired)");
            }
        }

        let before = self.sessions.len();
        self.sessions.retain(|_, expires_at| *expires_at > now);
        if before > 0 && self.sessions.is_empty() {
            // The heartbeat timeout already elapsed the disconnect window, so
            // losing the last live session to a missed keep-alive is fatal immediately.
            self.reported_fatal = true;
            return Some("last frontend connection timed out on heartbeat");
        }

        None
    }
}
