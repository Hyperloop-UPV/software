//! Public lifecycle snapshots; observers never borrow the writer's file handles.

use std::path::PathBuf;

use tokio::sync::watch;

use super::{Error, SessionId, TimeUnit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Inactive,
    Starting,
    Recording,
    Stopping,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// Unique even if a later session replaces the same directory.
    pub id: SessionId,
    pub directory: PathBuf,
    pub date: String,
    pub time_unit: TimeUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Requested,
    Emergency,
    Saturation,
    WriteError,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopReport {
    pub session: SessionInfo,
    pub reason: StopReason,
    /// Every file close was attempted; nonempty means the drain failed.
    pub errors: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Status {
    pub phase: Phase,
    pub session: Option<SessionInfo>,
    /// Retained across starts and replaced by the next completed stop.
    pub last_stop: Option<StopReport>,
    pub last_error: Option<String>,
    /// Lifetime counters, sampled on flush ticks and lifecycle transitions.
    pub metrics: Metrics,
}

/// Writer-owned counters: no per-event atomics, locks or watch notifications.
/// Rows count successful CSV row writes into buffers, not durable disk writes.
/// Queue peak is the maximum observed by the consumer, not a producer-side peak.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Metrics {
    pub events_consumed: u64,
    pub rows_written: u64,
    pub skipped_events: u64,
    pub invalid_events: u64,
    pub queue_current: usize,
    pub queue_peak: usize,
    pub queue_capacity: usize,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            phase: Phase::Inactive,
            session: None,
            last_stop: None,
            last_error: None,
            metrics: Metrics::default(),
        }
    }
}

/// Notifications may coalesce; use `current` for the latest complete snapshot.
#[derive(Debug)]
pub struct StatusReceiver {
    changes: watch::Receiver<Status>,
}

impl StatusReceiver {
    pub(super) fn new(changes: watch::Receiver<Status>) -> Self {
        Self { changes }
    }

    pub fn current(&self) -> Status {
        self.changes.borrow().clone()
    }

    pub async fn changed(&mut self) -> Result<Status, Error> {
        if self.current().phase == Phase::Closed {
            return Err(Error::WorkerClosed);
        }
        self.changes
            .changed()
            .await
            .map_err(|_| Error::WorkerClosed)?;
        Ok(self.current())
    }
}

pub(super) fn checked_report(report: Option<StopReport>) -> Result<Option<StopReport>, Error> {
    if let Some(report) = &report
        && !report.errors.is_empty()
    {
        return Err(Error::RecordingFailed(report.errors.clone()));
    }
    Ok(report)
}
