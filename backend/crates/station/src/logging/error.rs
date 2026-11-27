//! Errors for recording setup, lifecycle transitions and the writer.
//!
//! Errors will preserve file context from `software_core::logger` and report
//! queue saturation, writer failure and invalid session transitions. Shutdown
//! must attempt to close all files even if closing one of them fails, and
//! return failures to the caller rather than report a successful stop.

use std::{io, path::PathBuf};

/// Errors preparing logging settings, directories and sessions.
#[derive(Debug, thiserror::Error)]
pub enum Error {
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
