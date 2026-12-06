//! Errors for recording setup, lifecycle transitions and the writer.
//!
//! Errors preserve file context from `software_core::logger` and report setup
//! or writer failures.
//! Shutdown attempts every file close and returns write failures to the caller.

use software_core::model::{AdjId, BoardId};
use std::{io, path::PathBuf};

/// Errors preparing logging settings, directories and sessions.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("board {0:?} is not declared in the logging ADJ")]
    UnknownBoard(BoardId),
    #[error("measurement {id:?} is not declared as data for board {board:?}")]
    UnknownMeasurement { board: BoardId, id: AdjId },
    #[error("packet {0:?} is not declared in the logging ADJ")]
    UnknownPacket(AdjId),
    #[error("packet {id:?} does not belong to board {board:?}")]
    PacketBoardMismatch { board: BoardId, id: AdjId },
    #[error("packet {0:?} has an unexpected ADJ type")]
    UnexpectedPacketType(AdjId),
    #[error("packet {0:?} value count differs from its ADJ measurement count")]
    MeasurementCount(AdjId),
    #[error("order {0:?} has a value that is not a finite number")]
    NonFiniteValue(AdjId),
    #[error("couldn't serialize the logged order parameters: {0}")]
    OrderPayload(#[source] serde_json::Error),
    #[error("invalid logging file component: {0:?}")]
    InvalidName(String),
    #[error("flush interval and flush byte threshold must be positive")]
    InvalidWriterOptions,
    #[error("the logging writer is closed or exited unexpectedly")]
    WorkerClosed,
    #[error("logging session ID space exhausted")]
    SessionIdExhausted,
    #[error("the logging session stopped with errors: {0:?}")]
    RecordingFailed(Vec<String>),
    /// A filesystem operation failed. The path identifies its destination.
    #[error("couldn't {operation} at {path:?}: {source}")]
    Io {
        /// Operation being attempted.
        operation: &'static str,
        /// Destination of the operation.
        path: PathBuf,
        /// Underlying filesystem error.
        #[source]
        source: io::Error,
    },
    /// A session destination is a file or symlink rather than a directory.
    #[error("refusing to replace a session path that is not a directory: {0:?}")]
    InvalidSessionPath(PathBuf),
    /// The session selection could not be represented as JSON.
    #[error("couldn't serialize the logging selection: {0}")]
    Selection(#[from] serde_json::Error),
    /// A date could not be converted to the recording timezone.
    #[error("couldn't determine the logging date in Europe/Madrid: {0}")]
    Date(#[from] jiff::Error),
    /// The shared logger could not write the metadata file.
    #[error(transparent)]
    Logger(#[from] software_core::logger::Error),
}
