use crate::{
    model::{AdjId, BoardId},
    protocol::{DecodeError, EncodeError},
};

/// Why an order could not be written. Failures before writing transmit no bytes;
/// write failures/timeouts may have transmitted a prefix or the entire frame.
/// Routing and encoding errors are returned only. Validated transport attempts
/// also produce [`TcpError::Send`] on the reporting channel. Like [`TcpError`],
/// the text leaves the board out for the application to name.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// The ID is absent from the index or is not an order.
    #[error("no order is declared with id {}", .0.0)]
    UnknownId(AdjId),
    /// The destination has no configured TCP client.
    #[error("its board has no configured TCP client")]
    NoClient(BoardId),
    /// The parameters cannot be represented by the protocol. No bytes were sent.
    #[error("could not encode order")]
    Encode {
        /// Destination board.
        board: BoardId,
        /// Original protocol error.
        #[source]
        source: EncodeError,
    },
    /// No active session exists, or the selected session ended before completion.
    #[error("TCP session is disconnected")]
    Disconnected(BoardId),
    /// Waiting for the writer or writing exceeded write_timeout.
    /// Expiry before writing leaves the session usable; expiry during writing closes it.
    #[error("TCP order write timed out")]
    Timeout(BoardId),
    /// Socket write failure. The session is closed and the order is never replayed.
    #[error("could not write order")]
    Write {
        /// Destination board.
        board: BoardId,
        /// Original I/O error, shared with the attempt's transport report.
        #[source]
        source: std::sync::Arc<std::io::Error>,
    },
}

/// A fault broadcast that was not confirmed on every configured board.
///
/// Produced by a failed broadcast: `offline` or `failed` is nonempty. The three
/// lists are sorted by ID. Success confirms write_all, not firmware execution.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "fault not confirmed: {} board(s) offline, {} write(s) failed",
    .offline.len(),
    .failed.len()
)]
pub struct Unreachable {
    /// Boards whose fault write completed.
    pub sent: Vec<BoardId>,
    /// Boards with no session when the broadcast started: nothing was written
    /// to them. Their connection state is already reported through
    /// `Connected`/`Disconnected`.
    pub offline: Vec<BoardId>,
    /// Boards whose write was attempted but not confirmed: the session ended,
    /// the write failed or the deadline elapsed. Some or all bytes may still
    /// have reached them.
    pub failed: Vec<BoardId>,
}

/// Something that went wrong on a board's TCP connection.
///
/// Every variant names its board; send-attempt reports also identify the order.
/// The text leaves the board out: its name comes from the ADJ, which only the
/// application has.
/// One board has one active connection at a time.
/// [`crate::net::Error::Tcp`] wraps this type in a [`crate::net::ErrorReport`].
#[derive(Debug, thiserror::Error)]
pub enum TcpError {
    /// The board sent the reserved fault frame (`00 00`).
    /// Reported without ending the session or triggering an automatic broadcast.
    #[error("signalled a fault (packet id 0)")]
    Fault {
        /// The board identified by this TCP connection.
        board: BoardId,
    },
    /// A validated order could not be sent. A timeout before writing does not
    /// imply a disconnected session.
    #[error("order {} could not be sent", order.0)]
    Send {
        /// Destination board resolved from the ADJ.
        board: BoardId,
        /// Order ID so the consumer can identify the rejected attempt.
        order: AdjId,
        /// NotConnected, TimedOut, or the underlying write failure.
        #[source]
        source: std::sync::Arc<std::io::Error>,
    },
    /// The connection could not be opened.
    #[error("could not connect")]
    Connect {
        /// The board that was being connected to.
        board: BoardId,
        /// The underlying I/O failure.
        #[source]
        source: std::io::Error,
    },

    /// A socket read failed, or the peer closed in the middle of a frame.
    #[error("could not read")]
    Read {
        /// The board whose connection could not be read.
        board: BoardId,
        /// The underlying I/O failure, including an incomplete-frame EOF.
        #[source]
        source: std::io::Error,
    },

    /// The frame at the front of the stream could not be decoded, or was still
    /// incomplete beyond the framing limit. This can indicate an ADJ mismatch
    /// or malformed firmware output.
    /// Classified as fatal for application policy: see [`TcpError::is_fatal`].
    #[error("could not decode a frame")]
    Decode {
        /// The board whose frame failed.
        board: BoardId,
        /// What [`crate::protocol`] said about it.
        #[source]
        source: DecodeError,
    },

    /// The ADJ hash, a keep-alive, a fault or a cancelled order failed to write.
    #[error("could not write")]
    Write {
        /// The board that was being written to.
        board: BoardId,
        /// The underlying I/O failure, including `TimedOut` for an elapsed frame deadline.
        #[source]
        source: std::io::Error,
    },
}

impl TcpError {
    /// Whether this error is classified as fatal for the application's fault policy.
    ///
    /// Only [`TcpError::Decode`] qualifies. An undecodable frame can indicate
    /// an ADJ/firmware mismatch or malformed output;
    /// the error alone does not establish its cause. The transport reports the
    /// failure, closes the session and attempts to reconnect. Reconnecting alone
    /// cannot repair an ADJ/firmware mismatch.
    ///
    /// This method only classifies the error: it neither broadcasts a fault nor
    /// terminates the process. The application consumes the error report and
    /// decides whether to call [`super::BoardClients::broadcast_fault`]. The Go
    /// backend called `SendFault()` directly when `DecodeNext` returned an error,
    /// including read failures; this module leaves that reaction to the caller.
    ///
    /// [`TcpError::Connect`], [`TcpError::Read`], [`TcpError::Write`] and
    /// [`TcpError::Send`] return false. [`TcpError::Fault`] also returns false:
    /// it reports a board fault without stopping transport. Connection and session failures use the
    /// reconnection path; a send timeout while waiting for the writer can leave
    /// the session usable. EOF within a partial frame is a read failure, not
    /// proof of an ADJ mismatch. `Disconnected` reports a session ending, not a
    /// determination that a board is permanently unavailable.
    pub fn is_fatal(&self) -> bool {
        match self {
            TcpError::Decode { .. } => true,
            TcpError::Connect { .. }
            | TcpError::Read { .. }
            | TcpError::Write { .. }
            | TcpError::Send { .. }
            | TcpError::Fault { .. } => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn io_error() -> std::io::Error {
        std::io::Error::from(std::io::ErrorKind::ConnectionRefused)
    }

    #[test]
    fn a_frame_that_will_not_decode_faults_the_pod() {
        let error = TcpError::Decode {
            board: BoardId(3),
            source: DecodeError::UnknownId(crate::model::AdjId(9999)),
        };

        // Classification is available to application policy without sending a fault.
        assert!(error.is_fatal());
    }

    #[test]
    fn a_board_that_is_not_up_yet_does_not_fault_the_pod() {
        let connect = TcpError::Connect {
            board: BoardId(3),
            source: io_error(),
        };
        let write = TcpError::Write {
            board: BoardId(3),
            source: io_error(),
        };

        // That is what the reconnection backoff is for.
        assert!(!connect.is_fatal());
        assert!(!write.is_fatal());
    }

    #[test]
    fn an_error_carries_its_board_and_leaves_naming_it_to_the_application() {
        let error = TcpError::Write {
            board: BoardId(3),
            source: io_error(),
        };

        // The text reaches the operator next to the board's ADJ name: the
        // raw id would only repeat it, worse.
        assert!(matches!(
            error,
            TcpError::Write {
                board: BoardId(3),
                ..
            }
        ));
        assert!(!error.to_string().contains("BoardId"), "{error}");
        assert!(
            !SendError::Disconnected(BoardId(3))
                .to_string()
                .contains("BoardId")
        );
    }
}
