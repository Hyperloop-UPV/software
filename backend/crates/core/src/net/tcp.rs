//! The TCP client: one connection per board, one task each.
//!
//! [`spawn`] starts one independent supervisor per board without a background order queue.
//! BoardClients route and encode orders, then write only to the current session.
//! Offline sends fail; connected callers wait for the writer within write_timeout.
//! Success confirms write_all, not firmware ACK.
//! Orders, heartbeats and faults share the same complete-frame writer.
//! Use [`spawn_managed`] to wait for supervisor shutdown. This module
//! exposes [`TcpError`], which [`super::Error::Tcp`] wraps, and defines the transport contract.
//! See [`super`] and `net/tcp/README.md`.
//!
//! # What this module is
//!
//! The backend is the **client**: it connects out to each board's
//! `TCP_SERVER` port, and never listens. One connection per board, each
//! one its own task with its own framing buffer and its own reconnection
//! state. That connection carries protections, messages and faults inbound,
//! and orders, heartbeats and faults outbound.
//!
//! # Entry point
//!
//! [`spawn`], taking [`TcpConfig`], an `Arc<Index>` and a
//! [`super::Reporter`], and returning [`BoardClients`] — the API is written
//! out below, with its reasoning on the items themselves. One call opens
//! **every** configured connection: one task per distinct board ID, so the
//! per-board bookkeeping stays here. The application submits orders through
//! [`BoardClients::send`], which resolves their destination from the index.
//!
//! # Contract
//!
//! - **Framing is this module's job.** TCP is a byte stream: a frame can
//!   arrive split across reads, and two frames can arrive glued together
//!   in one read — both are normal, and the second is the common case.
//!   So: accumulate into a per-connection buffer, run
//!   [`crate::protocol::tcp::decode_next`] against a `&mut Cursor` over
//!   it, and on success advance the buffer by `cursor.position()`. Never
//!   consume from the buffer unless a frame parsed in full, or the stream
//!   is permanently misaligned. All decode errors are deferred while at most
//!   374 bytes remain, including errors that do not mean incomplete input.
//!   The largest supported inbound frame is 374 bytes (`2 + 4 + 48 + 320`),
//!   so an undecodable suffix beyond that limit ends the session and triggers
//!   reconnection. Complete frames are extracted before applying this limit.
//! - **An inbound fault is a reserved frame.** At a frame boundary, `00 00`
//!   consumes exactly two bytes before ADJ-dependent decoding. Split IDs wait
//!   for both bytes. Each occurrence reports [`TcpError::Fault`] with the
//!   connection's board, without closing the session or broadcasting a fault.
//!   Ordinary frames following it are still decoded; the application decides
//!   whether to propagate the board fault.
//! - **One exclusive writer per connection.** Normal orders write in their
//!   callers, waiting for the same mutex as heartbeats and faults. One deadline
//!   covers waiting and writing. No frames interleave, and there are no per-kind
//!   priorities. Cancelling before writing leaves the session usable; cancelling
//!   an unfinished write closes it.
//! - **Be ready to be told to propagate the fault.** The application
//!   decides when; this module is what can actually write, so it
//!   exposes [`BoardClients::broadcast_fault`], which puts **the order with id
//!   0** — the fault, same as the Go backend's `SendFault` — into every
//!   board's current writer concurrently, bounded by `write_timeout` for the
//!   whole attempt. It reports which writes could not be confirmed instead of
//!   collapsing them into one opaque error, since a fault that only
//!   half-landed is exactly what the operator has to know. The same path
//!   can be used by application policies for received protections or errors.
//!   No automatic trigger or once-per-incident guard is implemented here.
//! - Reconnection with exponential backoff and unlimited retries,
//!   configurable OS-level keep-alive independent of the application heartbeat,
//!   `linger = 0` for abortive close when a socket is dropped. This may discard
//!   unsent bytes; socket write completion does not guarantee firmware receipt.
//! - Report through [`super::Reporter`] only: [`super::Event::Connected`]
//!   and [`super::Event::Disconnected`] per connection,
//!   [`super::Event::Received`] per ordinary frame, and [`TcpError`] on the error
//!   channel. Never stamp a timestamp by hand — the reporter
//!   does it. Never touch disk, WebSocket or aggregation.
//! - **A terminal decode failure is fatal**: see [`TcpError::is_fatal`]. An
//!   unsuccessful attempt on at most 374 pending bytes is deferred;
//!   the framing rule waits for more bytes without proving the suffix valid. Log a
//!   terminal failure and report it on the error channel, which is all this
//!   module does about it. Sending the pod to fault is not `net`'s call to make:
//!   whoever consumes the error channel reads [`TcpError::is_fatal`] and
//!   decides, which also keeps the "fault once" guard in one place
//!   instead of one per transport. The stream cannot be resynchronised
//!   mid-frame, though, so this module does close the connection and let
//!   the reconnection loop reopen it — reconnecting will not fix a
//!   mismatched ADJ, so expect the same frame to fail again.
//! - Everything else is decided here, locally: a failed connect or write
//!   is what the backoff is for, and only the report goes up.

use super::Reporter;
use crate::{
    model::{BoardId, Port},
    protocol::Index,
};
use serde::Deserialize;
use std::{collections::HashMap, net::SocketAddr, num::NonZeroU32, sync::Arc, time::Duration};
use tokio::task::JoinSet;

mod backoff;
mod board_clients;
mod board_handle;
mod connection;
mod endpoint;
mod error;
mod framing;
mod heartbeat;
mod reader;
mod session;
mod supervisor;
mod writer;

pub use backoff::Backoff;
pub use board_clients::BoardClients;
pub use board_handle::BoardHandle;
pub use error::{SendError, TcpError, Unreachable};

/// One board to keep a connection to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardLink {
    /// Whose connection this is. Every report about it names this board,
    /// which is the whole identity of a link.
    pub board: BoardId,
    /// Where to connect: the board's `ip` + its `ports["TCP_SERVER"]`.
    pub addr: SocketAddr,
    /// The fixed local port to bind the client side to (`TCP_CLIENT + i`
    /// in the Go backend). Socket setup uses abortive close (`linger = 0`)
    /// when tearing down a connection; subsequent bind failures are reported
    /// and retried through the normal connection path.
    /// Zero requests an OS-assigned port, useful for isolated local tests.
    pub local_port: Port,
}

/// How to run the TCP client.
///
/// Everything here is resolved by the application before `net` is reached: this
/// module reads no config file, and it does not read the ADJ to find its
/// peers either. That is also what lets a test point it at a fake peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TcpConfig {
    /// One entry per board to connect to, already filtered by what the
    /// config file lists: a board the ADJ declares but the config does
    /// not name gets no client at all.
    pub boards: Vec<BoardLink>,
    /// Bound on each connection attempt.
    pub connect_timeout: Duration,
    /// What to wait between attempts. It starts over only after a session
    /// that lasted at least its longest wait.
    pub backoff: Backoff,
    /// Period of the application-level heartbeat: an empty order with ID 1.
    /// Zero disables it. The first send waits one period; subsequent periods
    /// start when the previous attempt finishes. Ordinary orders do not reset
    /// the timer, and overdue sends never accumulate into a catch-up burst.
    /// Each spawned supervisor supplies this period to its session writer.
    pub heartbeat: Duration,
    /// Bound on waiting for the writer and writing a complete frame.
    /// Also bounds each entire fault attempt, including its wait for the writer.
    /// Expiry before writing leaves the session usable; expiry during writing closes it.
    pub write_timeout: Duration,
    /// OS TCP keep-alive settings for each new socket, including reconnections.
    /// Independent of [`Self::heartbeat`].
    pub os_keep_alive: OsKeepAlive,
}

/// Socket probe settings applied when OS TCP keep-alive is enabled.
///
/// The OS counts both times in whole seconds: they are rounded down, and
/// anything under one second becomes one second, because the kernel rejects
/// zero. The probe count cannot be zero either, so it is a [`NonZeroU32`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OsKeepAlive {
    /// Whether to enable TCP keep-alive on the socket.
    pub enable: bool,
    /// Idle time before the first probe.
    pub time: Duration,
    /// Time between unanswered probes.
    pub interval: Duration,
    /// Number of unanswered probes before TCP considers the connection lost.
    pub retries: NonZeroU32,
}

impl OsKeepAlive {
    /// OS keep-alive turned off. The other fields are not applied.
    #[must_use]
    pub const fn disabled() -> Self {
        Self {
            enable: false,
            time: Duration::ZERO,
            interval: Duration::ZERO,
            retries: NonZeroU32::MIN,
        }
    }
}

/// Opens a connection to every board in `config.boards`.
///
/// One call, one task per board: the per-connection bookkeeping stays in
/// this module, and the application submits orders through the [`BoardClients`]
/// that come back, letting the index select their destination.
///
/// `index` is the only part of the ADJ this module needs: it decodes
/// inbound frames and encodes outbound orders against it. The application owns
/// it and hands out clones; it is read-only here, and a reload of the ADJ
/// is a new [`Index`] with new tasks, never a mutation of this one.
///
/// Connecting is *not* done before spawning, unlike [`super::udp`]: a
/// board that is not up yet is normal, so a failed attempt is a report
/// and a retry, never a startup failure.
///
/// Each board gets an active-session endpoint and a supervisor with independent
/// backoff state, sharing the immutable index and Reporter channels. Repeated
/// board IDs keep their first link and log a warning; no duplicate task is started.
/// An empty board list returns empty handles without opening a connection.
///
/// This API detaches the tasks. Use [`spawn_managed`] to retain their handles.
/// Closing either Reporter consumer stops the supervisors;
/// consume both channels concurrently while running. Dropping BoardClients alone
/// does not stop supervisors; close a Reporter consumer to cancel them.
/// No application handshake or hash exchange is performed. Fault broadcast is
/// explicit through [`BoardClients::broadcast_fault`], never triggered automatically.
///
/// # Panics
///
/// Starting a nonempty configuration outside a Tokio runtime panics, as does
/// [`tokio::spawn`].
pub fn spawn(config: TcpConfig, index: Arc<Index>, reporter: Reporter) -> BoardClients {
    let (clients, mut tasks) = spawn_managed(config, index, reporter);
    tasks.0.detach_all();
    clients
}

/// Owns the supervisors started by [`spawn_managed`]. Dropping it requests cancellation.
#[derive(Debug)]
#[must_use]
pub struct TcpTasks(JoinSet<()>);

impl TcpTasks {
    /// Cancels every supervisor and waits for its session cleanup to finish.
    pub async fn shutdown(mut self) {
        self.0.abort_all();
        while let Some(result) = self.0.join_next().await {
            if let Err(error) = result
                && !error.is_cancelled()
            {
                tracing::error!(%error, "TCP supervisor task failed");
            }
        }
    }
}

/// Starts the same clients as [`spawn`] and retains ownership of their tasks.
///
/// # Panics
/// Starting a nonempty configuration outside a Tokio runtime panics.
pub fn spawn_managed(
    config: TcpConfig,
    index: Arc<Index>,
    reporter: Reporter,
) -> (BoardClients, TcpTasks) {
    tracing::debug!(
        configured_boards = config.boards.len(),
        connect_timeout = ?config.connect_timeout,
        write_timeout = ?config.write_timeout,
        heartbeat = ?config.heartbeat,
        backoff = ?config.backoff,
        os_keep_alive = ?config.os_keep_alive,
        "Starting TCP clients"
    );
    // One handle per board, for `BoardClients` to send orders and faults through.
    let mut boards = HashMap::with_capacity(config.boards.len());
    // The supervisors, one task per board, owned by the returned `TcpTasks`.
    let mut tasks = JoinSet::new();
    // Shared read-only by every supervisor.
    let config = Arc::new(config);
    for &link in &config.boards {
        // One session per board: a second link to the same board would race the first.
        if boards.contains_key(&link.board) {
            tracing::warn!(board = ?link.board, "ignoring duplicate TCP board link");
            continue;
        }
        let handle = start_board(link, &config, &index, &reporter, &mut tasks);
        boards.insert(link.board, handle);
    }
    (
        BoardClients::new(boards, index, config.write_timeout),
        TcpTasks(tasks),
    )
}

/// Spawns the supervisor that keeps `link`'s board connected, and returns the
/// handle that writes to it. Both share one endpoint: the handle always writes
/// through whichever session the supervisor has open, or finds none.
fn start_board(
    link: BoardLink,
    config: &Arc<TcpConfig>,
    index: &Arc<Index>,
    reporter: &Reporter,
    tasks: &mut JoinSet<()>,
) -> BoardHandle {
    let endpoint = endpoint::Endpoint::default();
    let handle = BoardHandle {
        board: link.board,
        index: Arc::clone(index),
        endpoint: endpoint.clone(),
        write_timeout: config.write_timeout,
        reporter: reporter.clone(),
    };
    let config = Arc::clone(config);
    let index = Arc::clone(index);
    let reporter = reporter.clone();
    tasks.spawn(async move {
        // It only returns once reporting is closed, and then nobody is left to tell.
        let _ = supervisor::supervise(&link, &config, &index, &reporter, &endpoint).await;
    });
    handle
}

#[cfg(test)]
mod manual_tests;

#[cfg(test)]
mod test_support;
