//! The shared UDP socket: one socket, receive-only, every board's
//! telemetry.
//!
//! # What this module is
//!
//! One socket bound to the backend's own address, carrying `Data` packets
//! from every board, and the fault (packet id 0) any of them may send.
//! Nothing is ever sent from it.
//!
//! # Entry point
//!
//! [`spawn_udp`], taking [`UdpConfig`], an `Arc<Index>` and a
//! [`super::Reporter`] — written out with its reasoning on the items
//! themselves. No handle comes back beyond the `JoinHandle`: there is no
//! writing side.
//!
//! # Contract
//!
//! - **No framing.** A datagram arrives whole or not at all, so
//!   `recv_from` already delivers exactly one packet and its length —
//!   none of [`super::tcp`]'s buffer applies here. Read into one reused
//!   64 KiB buffer and a datagram can never be silently truncated,
//!   whatever the ADJ grows to.
//! - The receive path decodes with
//!   [`crate::protocol::udp::decode_datagram`], resolves the board and reports it
//!   (a fault skips the first two, see below). No disk, no WebSocket, no
//!   aggregation.
//! - **Packet id 0 is a fault** ([`UdpError::Fault`]): what a board sends
//!   when it has detected an error. It is recognised by its id alone,
//!   **before** decoding: it is not in the ADJ, the [`crate::protocol::Index`]
//!   is not consulted and nothing after the id is read. It goes down the
//!   error channel with the address it came from, the only thing that
//!   says which board sent it.
//! - [`super::Notification::board`] comes from the decoded packet's id,
//!   through [`crate::protocol::Index`] — every
//!   [`crate::model::PacketDef`] carries its `board` — so that a
//!   notification looks the same whichever transport brought it. That is
//!   one `HashMap` lookup per datagram, done here once rather than
//!   repeated by every consumer downstream.
//! - **An error names its board too, when it can.** A fault or a datagram
//!   that will not decode has no id to resolve, so its board comes from
//!   the address it was sent from, through [`UdpConfig::boards`]. Both
//!   variants carry the address and that board (`None` if the address
//!   belongs to no board), so the consumer gets the identity ready, as it
//!   does from [`super::tcp`]. The lookup only happens on those two paths,
//!   never for a datagram that decodes.
//! - **A decode failure is reported as fatal** (see [`UdpError::is_fatal`]),
//!   but acting on it is not this module's call. Nothing corrupts a
//!   datagram in flight — UDP checksums it and the pod's network does not
//!   fragment it — so a datagram that will not decode most likely means
//!   the ADJ this backend loaded does not describe what the boards are
//!   actually sending. This module traces it and reports it on the error
//!   channel, exactly as [`super::tcp`] does — and that is all. Whoever
//!   consumes the error channel decides what happens next (sending the
//!   pod to fault, shutting down), which also keeps the "fault once" guard
//!   in one place rather than one per transport.
//! - **Every failure is reported, but the trace is rate-limited.** A
//!   mismatched ADJ fails on every datagram that follows, several thousand
//!   a second. Each one still goes down the error channel, so the consumer
//!   sees them all; the trace gets the first one and then at most one line
//!   a second, carrying how many were left out since the previous line.
//!   Decode failures and faults are limited separately, so a burst of one
//!   never hides the other.
//! - [`super::Event::Connected`]/[`super::Event::Disconnected`] are never
//!   emitted: there is no connection to come up or go down.
//! - **Each board has its own [`UdpConfig::timeout`].** Its deadline starts
//!   with its first identified datagram and resets only on its own traffic,
//!   including faults and decode failures when the sender is known. A board
//!   that has never sent a datagram is not watched. Deadlines are checked
//!   only once the socket has nothing left to read: datagrams queued while
//!   the loop was busy reporting are read first, so a slow consumer delays
//!   the check instead of causing a false timeout. Expiry reports [`UdpError::Timeout`] and stops
//!   receiving; `station` decides how to send the fault. This measures socket reads, not
//!   arrival times in the kernel or silence from each individual board.
//! - Binding happens **before** the task is spawned, so a bad address is
//!   a startup failure returned to whoever is composing the backend
//!   (`station`), not something reported once
//!   everything is already running. Hence the entry point returns
//!   `Result<JoinHandle<()>, UdpError>`.
//!
//! # Stopping
//!
//! The loop stops on its own when a report fails because the consumer is
//! gone, a socket read fails, or the configured receive deadline expires.
//! Reporting the receive failure can still wait for error-channel capacity.
//!
//! To stop it at a moment of the caller's choosing (a shutdown), call
//! [`JoinHandle::abort`] on the handle [`spawn_udp`] returns. That is safe:
//! the task holds nothing that needs flushing, and all that is lost is
//! whatever was still sitting in the kernel's receive buffer.
//!
//! # Tests
//!
//! Kept out of this file, next to it in `udp/`:
//!
//! - `tests.rs` — unit tests, and tests through a real socket on loopback.
//! - `test_support.rs` — the fixtures both share: a minimal ADJ index,
//!   loopback sockets, and waits on the reporter's channels that fail
//!   instead of hanging.
//! - `manual_tests.rs` — `manual_udp_load`, an ignored load probe that
//!   checks the loop keeps up with 25 Mbit/s of 76-byte datagrams:
//!
//! ```sh
//! cargo test -p software-core --features net --release manual_udp_load -- --ignored --nocapture
//! ```

use super::{Closed, Reporter};
use crate::model::{BoardId, Packet};
use crate::protocol::{DecodeError, Index};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;
use tracing::{debug, error, info, trace, warn};

/// How to set the shared socket up.
///
/// Everything here is resolved by `station` before `net` is reached: this
/// module reads no config file and no ADJ of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpConfig {
    /// Where to bind: the backend's own address, `addresses["backend"]`
    /// and `ports["UDP"]` in the ADJ's `general_info.json`.
    pub addr: SocketAddr,
    /// `SO_RCVBUF` to request, in bytes.
    ///
    /// The only thing absorbing a stall of the receive loop, since the
    /// kernel drops the tail silently once it is full.
    ///
    /// The margin it buys is counted in **datagrams**, not bytes: the
    /// kernel charges each datagram its bookkeeping on top of its payload.
    /// Measured on Linux over loopback, a 76-byte datagram (the average of
    /// the H11 packets) takes about 960 bytes of buffer, so 2 MiB requested
    /// (4 MiB granted, see below) holds about 4,400 datagrams — roughly
    /// 0.1 s at 25 Mbit/s of 76-byte datagrams (~41,000 a second). A real
    /// network card's driver may charge a different amount; measure on the
    /// station's own machine.
    ///
    /// **This margin can be widened** by requesting more and raising the OS
    /// limit so that the request is granted. On Linux, with
    /// `sudo sysctl -w net.core.rmem_max=16777216` (16 MiB) and 16 MiB
    /// requested here, 32 MiB are granted: by the figure above about 35,000
    /// datagrams, roughly 0.8 s at that rate. `sysctl -w` is lost on reboot;
    /// to keep it, put `net.core.rmem_max = 16777216` in a file under
    /// `/etc/sysctl.d/`. The limits on Windows and macOS have not been checked.
    ///
    /// The operating system may grant less than this — Linux silently caps
    /// it at `net.core.rmem_max` — so [`spawn_udp`] reads the granted size back
    /// and warns when it is smaller than requested.
    pub recv_buffer: usize,
    /// Which board each address belongs to, so that an error can name the
    /// board it came from: [`UdpError::Decode`] and [`UdpError::Fault`].
    ///
    /// Built from the ADJ with [`crate::model::PodData::boards_by_ip`]. An
    /// address missing from it is not refused: its errors just carry no
    /// board.
    pub boards: HashMap<IpAddr, BoardId>,
    /// Maximum time without reading another datagram from each board.
    /// Each board starts being watched on its first identified datagram;
    /// only its own traffic resets its deadline. Boards that have never
    /// sent are not watched. Expiry reports [`UdpError::Timeout`] with the
    /// silent board and stops the receiver. `station` uses 100 ms.
    pub timeout: Duration,
}

/// Binds the shared socket and spawns the receive loop.
///
/// Binding happens here, **before** the task, so that a bad address is a
/// startup failure handed back to whoever is composing the backend rather
/// than something reported once everything is already running.
///
/// `adj` is the only part of the ADJ this module needs: it maps a decoded
/// id to its [`crate::model::PacketDef`], for the decode itself and for
/// the `board` every [`super::Notification`] carries. `station` owns it
/// and hands out clones; it is read-only here, and a reload of the ADJ is
/// a new [`Index`] with a new task, never a mutation of this one.
///
/// The returned handle is also how to stop the task: see the module's
/// "Stopping" section.
///
/// # Errors
///
/// [`UdpError::Bind`] only — every later failure goes out through
/// `reporter`, since by then there is nobody left to return it to.
pub fn spawn_udp(
    config: UdpConfig,
    adj: Arc<Index>,
    reporter: Reporter,
) -> Result<JoinHandle<()>, UdpError> {
    let socket = bind_telemetry_socket(&config)?;
    debug!(addr = %config.addr, boards = config.boards.len(), "UDP receiver started");
    let handle = tokio::spawn(receive_telemetry(
        socket,
        adj,
        config.boards,
        reporter,
        config.timeout,
    ));
    Ok(handle)
}

/// Binds a UDP socket and configures its OS-level receive buffer size (`SO_RCVBUF`).
fn bind_telemetry_socket(config: &UdpConfig) -> Result<tokio::net::UdpSocket, UdpError> {
    // Bind using the standard library socket first so we can configure non-blocking mode.
    let std_socket = std::net::UdpSocket::bind(config.addr).map_err(|source| UdpError::Bind {
        addr: config.addr,
        source,
    })?;

    // Tokio requires the underlying std socket to be in non-blocking mode.
    std_socket
        .set_nonblocking(true)
        .map_err(|source| UdpError::Bind {
            addr: config.addr,
            source,
        })?;

    // Convert the standard socket into an async Tokio UdpSocket.
    let socket = tokio::net::UdpSocket::from_std(std_socket).map_err(|source| UdpError::Bind {
        addr: config.addr,
        source,
    })?;

    // Asking is not getting: Linux caps the request at `net.core.rmem_max`
    // without returning an error, so the size actually granted has to be
    // read back. Linux also reports back twice what it granted (it reserves
    // the other half for bookkeeping, see socket(7)): with `rmem_max` at
    // 4 MiB, asking for 2 MiB reads back 4 MiB and asking for 16 MiB reads
    // back 8 MiB. So on Linux a full grant reads back as twice the request,
    // and anything less means the request was capped. Elsewhere the value
    // read back is compared with the request as is.
    let full_grant = if cfg!(target_os = "linux") {
        config.recv_buffer.saturating_mul(2)
    } else {
        config.recv_buffer
    };
    let sock_ref = socket2::SockRef::from(&socket);
    let granted = sock_ref
        .set_recv_buffer_size(config.recv_buffer)
        .and_then(|()| sock_ref.recv_buffer_size());
    match granted {
        Ok(granted) if granted >= full_grant => {
            info!(
                addr = %config.addr,
                requested = config.recv_buffer,
                granted,
                "SO_RCVBUF set"
            );
        }
        Ok(granted) => {
            warn!(
                addr = %config.addr,
                requested = config.recv_buffer,
                granted,
                "SO_RCVBUF is smaller than requested, so a stall loses datagrams sooner; \
                 raise the OS limit (net.core.rmem_max on Linux) for more margin"
            );
        }
        Err(e) => {
            warn!(
                addr = %config.addr,
                requested = config.recv_buffer,
                %e,
                "could not set SO_RCVBUF, using system default"
            );
        }
    }

    Ok(socket)
}

/// Reads, decodes and reports datagrams, watching each board with one shared timer.
async fn receive_telemetry(
    socket: tokio::net::UdpSocket,
    adj: Arc<Index>,
    boards: HashMap<IpAddr, BoardId>,
    reporter: Reporter,
    timeout: Duration,
) {
    // Reusable 64 KiB buffer — a datagram can never be silently truncated.
    let mut buf = vec![0u8; 64 * 1024];
    let mut traces = ReceiveTraces::default();
    let mut board_deadlines = HashMap::new();
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);

    let receive_error = loop {
        let received = tokio::select! {
            biased;
            // Reading first: a datagram already waiting in the socket is not
            // silence. A stall of this loop (reporting waiting for a full
            // channel) must not turn queued traffic into a timeout.
            received = socket.recv_from(&mut buf) => received,
            () = &mut deadline, if !board_deadlines.is_empty() => {
                if let Some((&board, &expires)) = board_deadlines.iter().min_by_key(|(_, at)| *at) {
                    if expires <= tokio::time::Instant::now() {
                        break UdpError::Timeout { board };
                    }
                    // Traffic may have moved the earliest deadline forward.
                    // Reuse this timer rather than resetting it on every packet.
                    deadline.as_mut().reset(expires);
                }
                continue;
            }
        };
        match received {
            Ok((len, from)) => {
                let received_at = tokio::time::Instant::now();
                let lookups = Lookups {
                    adj: &adj,
                    boards: &boards,
                };
                match decode_and_report(&buf[..len], from, lookups, &reporter, &mut traces).await {
                    Ok(Some(board)) => {
                        let first_board = board_deadlines.is_empty();
                        let expires = received_at + timeout;
                        board_deadlines.insert(board, expires);
                        if first_board {
                            deadline.as_mut().reset(expires);
                        }
                    }
                    Ok(None) => {}
                    Err(Closed) => {
                        debug!("UDP receiver stopped: its reporting consumer is gone");
                        return;
                    }
                }
            }
            Err(source) => break UdpError::Recv { source },
        }
    };

    error!(%receive_error, "UDP receive error");
    let _ = reporter.report(receive_error).await;
}

/// The first two bytes of a fault datagram: packet id 0, little-endian
/// like every id on the wire.
///
/// A board that has detected an error sends it. It is not declared in the
/// ADJ, and the Go backend broadcasts the same id to every board when it
/// raises a fault itself (`SendFault`).
const FAULT_ID: [u8; 2] = 0u16.to_le_bytes();

/// The two read-only tables the receive loop resolves a datagram against,
/// bundled so that [`decode_and_report`] takes one argument for both.
///
/// They answer the same question, "which board is this from?", for two
/// kinds of datagram:
///
/// - **One that decodes** carries an id, and the [`Index`] leads from the id
///   to its [`crate::model::PacketDef`], which names its board.
/// - **One that never gets an id**, a fault (packet id 0) or a datagram that
///   fails to decode, only has the sender's address. `boards` leads from
///   that address to its board, so that its error can still name the board
///   ([`UdpError::Fault`], [`UdpError::Decode`]).
///
/// `boards` is the ADJ's own data, not a second definition of it: it is
/// built once from [`crate::model::PodData`] with
/// [`crate::model::PodData::boards_by_ip`], and comes in through
/// [`UdpConfig::boards`]. It is not in the [`Index`] because the index knows
/// nothing about addresses on purpose (see its docs), and it is not looked up
/// in `PodData` directly so that UDP gets only what it uses, not the whole
/// pod.
#[derive(Debug, Clone, Copy)]
struct Lookups<'a> {
    /// A decoded id to its definition, and through it to its board.
    adj: &'a Index,
    /// A sender's IP to its board, for the datagrams that have no id.
    boards: &'a HashMap<IpAddr, BoardId>,
}

impl Lookups<'_> {
    /// The board `from` belongs to, or `None` if its IP is no board's. Only
    /// the IP counts: a board is identified by its address, not by the port
    /// it sends from.
    fn board_at(&self, from: SocketAddr) -> Option<BoardId> {
        self.boards.get(&from.ip()).copied()
    }
}

/// Decodes a single datagram slice against the ADJ and forwards the result or error to `reporter`.
///
/// A fault (packet id 0, see [`FAULT_ID`]) is reported before any of that,
/// without looking at the ADJ.
///
/// Returns the resolved board so the caller can update its receive deadline,
/// or `None` when the datagram cannot be attributed to a board. A closed
/// reporting channel returns [`Closed`] and tells the caller to stop.
async fn decode_and_report(
    bytes: &[u8],
    from: SocketAddr,
    lookups: Lookups<'_>,
    reporter: &Reporter,
    traces: &mut ReceiveTraces,
) -> Result<Option<BoardId>, Closed> {
    if bytes.starts_with(&FAULT_ID) {
        let board = lookups.board_at(from);
        if let Some(suppressed) = traces.fault.should_trace(Instant::now()) {
            error!(%from, ?board, suppressed, "a board signalled a fault (packet id 0)");
        }
        reporter.report(UdpError::Fault { from, board }).await?;
        return Ok(board);
    }

    let packet = match crate::protocol::udp::decode_datagram(bytes, lookups.adj) {
        Ok(p) => p,
        Err(source) => {
            let board = lookups.board_at(from);
            if let Some(suppressed) = traces.decode.should_trace(Instant::now()) {
                error!(%from, ?board, %source, suppressed, "UDP datagram could not be decoded");
            }
            let error = UdpError::Decode {
                from,
                board,
                source,
            };
            reporter.report(error).await?;
            return Ok(board);
        }
    };

    // A second lookup of the id `decode_datagram` has just resolved: it
    // returns the packet, not its definition. Decoding already rejected
    // any id the index does not know, so this branch is not expected to
    // run; it is handled rather than unwrapped because the decode lives
    // in another module. One extra `HashMap` lookup per datagram is not
    // worth changing `protocol`'s API to avoid.
    let Some(packet_def) = lookups.adj.packet(packet.id) else {
        warn!(id = ?packet.id, "decoded packet id not in index");
        return Ok(None);
    };

    let board = packet_def.board;
    trace!(%from, ?board, id = ?packet.id, bytes = bytes.len(), "UDP datagram decoded");

    reporter
        .notify(board, super::Event::Received(Packet::Data(packet)))
        .await?;
    Ok(Some(board))
}

/// How often, at most, each kind of failure reaches the trace.
const TRACE_INTERVAL: Duration = Duration::from_secs(1);

/// The receive loop's trace rate limits, one per kind of failure, so that
/// a burst of decode failures never hides a fault from the trace, nor the
/// other way round.
#[derive(Debug, Default)]
struct ReceiveTraces {
    /// Datagrams that would not decode.
    decode: TraceRateLimit,
    /// Faults (packet id 0).
    fault: TraceRateLimit,
}

/// Rate limit for tracing one kind of failure.
///
/// Only the trace is limited: every failure is still reported down the
/// error channel. A burst that stops is summed up by the next failure
/// that gets traced, so if no further failure ever comes, its count is
/// only in the error channel — which already had every one of them.
#[derive(Debug, Default)]
struct TraceRateLimit {
    /// Failures not traced since the last one that was.
    suppressed: u64,
    /// When a failure was last traced.
    last: Option<Instant>,
}

impl TraceRateLimit {
    /// Decides whether the failure seen at `now` is traced.
    ///
    /// `Some(n)` means trace it, `n` being how many were left out since the
    /// previous traced one (`0` for the first). `None` means count it
    /// only. `now` is a parameter rather than read here so that the
    /// decision can be tested without waiting for real time to pass.
    fn should_trace(&mut self, now: Instant) -> Option<u64> {
        match self.last {
            Some(last) if now.saturating_duration_since(last) < TRACE_INTERVAL => {
                self.suppressed += 1;
                None
            }
            _ => {
                self.last = Some(now);
                Some(std::mem::take(&mut self.suppressed))
            }
        }
    }
}

/// Something that went wrong on the shared UDP socket, or that a board
/// says went wrong ([`UdpError::Fault`]).
///
/// [`UdpError::Decode`] and [`UdpError::Fault`] concern one datagram, so
/// they carry the address it came from, the only identity that always
/// exists, and the board that address belongs to, when it belongs to one
/// (see [`UdpConfig::boards`]). [`UdpError::Timeout`] names the silent board.
/// [`UdpError::Bind`] and [`UdpError::Recv`] concern the shared socket,
/// which belongs to no board.
#[derive(Debug, thiserror::Error)]
pub enum UdpError {
    /// The socket could not be bound, so no telemetry will arrive at all.
    #[error("could not bind the shared UDP socket to {addr}")]
    Bind {
        /// The address it was being bound to.
        addr: SocketAddr,
        /// The underlying I/O failure.
        #[source]
        source: std::io::Error,
    },

    /// Receiving on the socket failed.
    #[error("could not receive on the shared UDP socket")]
    Recv {
        /// The underlying I/O failure.
        #[source]
        source: std::io::Error,
    },

    /// A datagram could not be decoded, which most likely means the loaded
    /// ADJ does not describe what the boards are sending. See
    /// [`UdpError::is_fatal`].
    #[error("could not decode a datagram from {from}")]
    Decode {
        /// Where the datagram came from.
        from: SocketAddr,
        /// The board `from` belongs to; `None` if it belongs to none.
        board: Option<BoardId>,
        /// What [`crate::protocol`] said about it.
        #[source]
        source: DecodeError,
    },

    /// A board has detected an error and said so with a fault: a datagram
    /// whose packet id is 0. Not a failure of this socket — the datagram
    /// arrived fine — but the pod telling the backend it is in trouble.
    #[error("the board at {from} signalled a fault (packet id 0)")]
    Fault {
        /// Where the fault came from. A fault carries nothing else that
        /// says which board sent it.
        from: SocketAddr,
        /// The board `from` belongs to; `None` if it belongs to none.
        board: Option<BoardId>,
    },

    /// A board sent no further datagram before [`UdpConfig::timeout`] expired.
    /// Its deadline is only active after its first identified datagram.
    #[error("no UDP datagram read before the receive timeout")]
    Timeout {
        /// The board whose receive deadline expired.
        board: BoardId,
    },
}

impl UdpError {
    /// Whether this module considers the error serious enough to send the
    /// pod to fault.
    ///
    /// A **hint** for whoever consumes the error channel, not a decision:
    /// `net` never raises the fault and never stops the process. What to
    /// do about a fatal error — sending the pod to fault, shutting the
    /// backend down, or something else — is decided by the application
    /// (`station`), which may also look at the error's details (such as
    /// the [`DecodeError`] variant) rather than at this answer alone.
    ///
    /// Runtime failures qualify because they concern the shared telemetry
    /// stream, rather than a single datagram.
    /// [`UdpError::Decode`] most likely means the loaded ADJ does not describe
    /// what the boards are sending, [`UdpError::Recv`] means receiving on
    /// the socket failed, and [`UdpError::Timeout`] means no datagram was
    /// read from a previously active board within [`UdpConfig::timeout`].
    /// This loop stops rather than retrying.
    ///
    /// [`UdpError::Fault`] is fatal by definition: it is a board asking for
    /// the pod to go to fault.
    ///
    /// [`UdpError::Bind`] never reaches the error channel: binding happens
    /// before the task is spawned, so it is a startup failure handed back
    /// to whoever composes the backend.
    pub fn is_fatal(&self) -> bool {
        match self {
            UdpError::Bind { .. }
            | UdpError::Recv { .. }
            | UdpError::Decode { .. }
            | UdpError::Fault { .. }
            | UdpError::Timeout { .. } => true,
        }
    }
}

#[cfg(test)]
mod manual_tests;

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod tests;
