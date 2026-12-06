//! File output for a tracing subscriber, enabled with the `trace` feature.
//!
//! The caller selects the path, creates its parent directory and configures the
//! subscriber's format and filters. Keep the returned guard until all producers
//! have stopped: dropping it requests a drain of the background writer.

use std::{fs::File, io, path::PathBuf};

use tracing_appender::non_blocking::{NonBlocking, NonBlockingBuilder, WorkerGuard};

/// File destination and behavior when the appender's bounded queue is full.
#[derive(Debug, Clone)]
pub struct TraceConfig {
    /// Full file path. Its parent directory must already exist.
    pub path: PathBuf,
    /// Drop and count entries when full (`true`), or wait for capacity (`false`).
    /// The count is available through the returned writer's `error_counter()`;
    /// it counts dropped entries, not filesystem failures.
    pub lossy: bool,
}

/// Create or truncate a trace file and start its background writer.
///
/// Use the writer with a JSON formatting layer for JSONL output. No subscriber
/// is installed here, and no rotation or extra queue is introduced. The guard
/// must outlive producers and be dropped during controlled application shutdown.
///
/// # Errors
///
/// Returns an I/O error if the destination cannot be opened. Background writes
/// and shutdown use `tracing-appender`'s error handling; this is not a fallible
/// flush or an acknowledgment that each entry reached disk.
pub fn open(config: TraceConfig) -> io::Result<(NonBlocking, WorkerGuard)> {
    let file = File::create(config.path)?;
    Ok(NonBlockingBuilder::default()
        .lossy(config.lossy)
        .finish(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_events_are_persisted_when_the_guard_is_dropped()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("trace.jsonl");
        let (writer, guard) = open(TraceConfig {
            path: path.clone(),
            lossy: false,
        })?;
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_max_level(tracing::Level::INFO)
            .with_writer(writer)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(session_id = 7, "session started");
            tracing::warn!("warning, with \"quotes\"\nand a newline");
            tracing::error!("file operation failed");
            tracing::debug!("filtered out");
        });
        drop(guard);

        let contents = std::fs::read_to_string(path)?;
        let events = contents
            .lines()
            .map(serde_json::from_str::<serde_json::Value>)
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(events.len(), 3);
        assert_eq!(events[0]["level"], "INFO");
        assert_eq!(events[0]["fields"]["session_id"], 7);
        assert_eq!(events[1]["level"], "WARN");
        assert_eq!(
            events[1]["fields"]["message"],
            "warning, with \"quotes\"\nand a newline"
        );
        assert_eq!(events[2]["level"], "ERROR");
        Ok(())
    }
}
