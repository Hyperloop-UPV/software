//! Lifecycle handle for the writer that owns event's data receiver.

use std::{
    sync::{Arc, Mutex},
    thread::JoinHandle,
    time::SystemTime,
};

use software_core::{model::PodData, protocol::Index};
use tokio::sync::{mpsc, oneshot, watch};

use crate::event::Notice;

use super::{
    BackendRun, Error, Phase, SessionInfo, SessionSelection, Status, StatusReceiver, StopReason,
    StopReport, ToLogging, WriterOptions, catalog::Catalog, control::Control,
    status::checked_report, writer,
};

/// The writer serializes controls and owns all session state. The independent
/// control channel remains usable even when event's data channel is full.
#[derive(Debug)]
pub struct Logging {
    controls: mpsc::UnboundedSender<Control>,
    status: watch::Receiver<Status>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Logging {
    /// Move event's existing receiver directly into the dedicated writer.
    /// No additional data channel or forwarding task is created.
    ///
    /// `notices` is a clone of event's ② sender: a session that stops on a
    /// write error sends a warning there, so the operator learns about it.
    pub fn new(
        run: BackendRun,
        pod_data: Arc<PodData>,
        index: Arc<Index>,
        input: mpsc::Receiver<ToLogging>,
        notices: mpsc::Sender<Notice>,
        options: WriterOptions,
    ) -> Result<Self, Error> {
        if let Err(error) = options.validate() {
            tracing::warn!(%error, "logging configuration rejected");
            return Err(error);
        }
        let directory = run.directory().to_path_buf();
        let catalog = Catalog::new(pod_data, index);
        let (controls, control_rx) = mpsc::unbounded_channel();
        let (status_tx, status) = watch::channel(Status::default());
        let worker = std::thread::Builder::new()
            .name("logging-writer".into())
            .spawn(move || {
                writer::run(run, input, control_rx, notices, status_tx, catalog, options)
            })
            .map_err(|source| {
                tracing::error!(directory = %directory.display(), error = %source, "could not spawn logging writer");
                Error::Io {
                    operation: "spawn the logging writer",
                    path: directory,
                    source,
                }
            })?;
        Ok(Self {
            controls,
            status,
            worker: Mutex::new(Some(worker)),
        })
    }

    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }
    pub fn subscribe(&self) -> StatusReceiver {
        StatusReceiver::new(self.status.clone())
    }

    /// Wait until files are ready; repeated play returns the existing session.
    /// Cancelling a caller's wait does not retract its already sent request.
    pub async fn play(&self, selection: SessionSelection) -> Result<SessionInfo, Error> {
        let (reply, response) = oneshot::channel();
        self.controls
            .send(Control::Play { selection, reply })
            .map_err(|_| Error::WorkerClosed)?;
        response.await.map_err(|_| Error::WorkerClosed)?
    }

    pub async fn stop(&self) -> Result<Option<StopReport>, Error> {
        self.stop_with_reason(StopReason::Requested).await
    }

    /// Stop the session while retaining event's receiver for a later restart.
    pub async fn emergency_stop(&self) -> Result<Option<StopReport>, Error> {
        self.stop_with_reason(StopReason::Emergency).await
    }

    async fn stop_with_reason(&self, reason: StopReason) -> Result<Option<StopReport>, Error> {
        let (reply, response) = oneshot::channel();
        self.controls
            .send(Control::Stop {
                reason,
                at: SystemTime::now(),
                reply,
            })
            .map_err(|_| Error::WorkerClosed)?;
        response.await.map_err(|_| Error::WorkerClosed)?
    }

    /// Close event input, drain accepted records, close files and join the writer.
    pub async fn shutdown(&self) -> Result<(), Error> {
        if self.status().phase != Phase::Closed {
            let (reply, response) = oneshot::channel();
            if self
                .controls
                .send(Control::Shutdown {
                    at: SystemTime::now(),
                    reply: Some(reply),
                })
                .is_ok()
            {
                // Input may have closed independently; still join and inspect
                // final status even if that race drops the acknowledgement.
                let _ = response.await;
            }
        }
        let worker = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(worker) = worker {
            tokio::task::spawn_blocking(move || worker.join())
                .await
                .map_err(|_| Error::WorkerClosed)?
                .map_err(|_| Error::WorkerClosed)?;
        }
        let status = self.status();
        checked_report(status.last_stop)?;
        if let Some(error) = status.last_error {
            return Err(Error::RecordingFailed(vec![error]));
        }
        Ok(())
    }
}

impl Drop for Logging {
    fn drop(&mut self) {
        // Bounded draining makes this fallback independent of producers that
        // would otherwise keep filling the data channel indefinitely.
        let _ = self.controls.send(Control::Shutdown {
            at: SystemTime::now(),
            reply: None,
        });
        if let Some(worker) = self
            .worker
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            // The writer's exit guard traces an unexpected exit at its source.
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests;
