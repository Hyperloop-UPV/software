//! Single data-channel consumer and owner of all session files.
//!
//! This runs on a dedicated OS thread with a private Tokio timer runtime. Disk
//! operations never run on the application's async workers. Lifecycle controls
//! have their own channel and do not need a free slot in event's data channel.
//!
//! A stop snapshots the number of queued events and drains that finite prefix,
//! excluding reception timestamps after its cutoff. Producers can keep running;
//! new traffic is consumed without recording once the session is inactive.

use std::{
    path::Path,
    time::{Duration, SystemTime},
};

use software_core::{logger::CsvFile, model::Packet, net::Event};
use tokio::sync::{mpsc, watch};

use super::{
    BackendRun, Error, Phase, Session, SessionId, SessionInfo, SessionSelection, Status,
    StopReason, StopReport, ToLogging,
    catalog::Catalog,
    control::Control,
    data::DataLogger,
    messages::MessagesLogger,
    order::OrderLogger,
    output::{close_files, flush_files},
    protections::ProtectionsLogger,
    session::RecordTime,
    status::checked_report,
};

/// Flush limits. Event owns the sole data channel and configures its capacity.
#[derive(Debug, Clone)]
pub struct WriterOptions {
    /// Maximum interval between flush attempts while a session is active.
    /// A slow filesystem operation can delay the next attempt.
    pub flush_interval: Duration,
    /// Per-file threshold. Only the file touched by a row is checked.
    pub flush_bytes: u64,
}

impl Default for WriterOptions {
    fn default() -> Self {
        Self {
            flush_interval: Duration::from_millis(250),
            flush_bytes: 64 * 1024,
        }
    }
}

impl WriterOptions {
    /// A zero timer would spin; a zero byte threshold would flush every row.
    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.flush_interval.is_zero() || self.flush_bytes == 0 {
            return Err(Error::InvalidWriterOptions);
        }
        Ok(())
    }
}

/// Owns every CSV handle for one session, grouped by the row format it writes.
/// Sharing these handles with producers would require locking around disk I/O.
#[derive(Debug)]
pub(super) struct SessionFiles {
    data: DataLogger,
    protections: ProtectionsLogger,
    orders: OrderLogger,
    messages: MessagesLogger,
}

impl SessionFiles {
    /// Opens selected measurement files, connected boards' protection files,
    /// and the two shared order/message files. Metadata is already prepared.
    /// A session is not published as recording until all of these opens succeed.
    pub fn open(
        directory: &Path,
        selection: &SessionSelection,
        catalog: &Catalog,
    ) -> Result<Self, Error> {
        Ok(Self {
            data: DataLogger::open(directory, &selection.measurements, catalog)?,
            protections: ProtectionsLogger::open(directory, &selection.connected_boards, catalog)?,
            orders: OrderLogger::open(directory)?,
            messages: MessagesLogger::open(directory)?,
        })
    }

    /// Dispatches a decoded event without copying its packet values.
    /// The catalog supplies board labels and packet definitions from the ADJ;
    /// each format writer also checks the touched file's byte flush threshold.
    pub fn write(
        &mut self,
        time: RecordTime,
        record: &ToLogging,
        threshold: u64,
        catalog: &Catalog,
    ) -> Result<(), Error> {
        let notification = match record {
            ToLogging::OrderSent { board, order, .. } => {
                let to = match board {
                    Some(board) => catalog.board(*board)?.name.as_str(),
                    None => "all",
                };
                return self.orders.write(time, order, to, threshold);
            }
            ToLogging::Received(notification) => notification,
        };
        let board = catalog.board(notification.board)?;
        match &notification.event {
            // Connection events have no row in the agreed CSV layouts.
            Event::Connected | Event::Disconnected => Ok(()),
            Event::Received(Packet::Data(packet)) => self.data.write(
                time.instant,
                board,
                packet,
                catalog.data(notification.board, packet.id)?,
                threshold,
            ),
            Event::Received(Packet::Protection(packet)) => {
                // The packet carries the triggered value and compound ID;
                // its severity, limits and measurement come from the ADJ.
                let (measurement, protection) =
                    catalog.protection(notification.board, packet.id)?;
                self.protections.write(
                    time.instant,
                    board,
                    packet,
                    measurement,
                    protection,
                    threshold,
                )
            }
            Event::Received(Packet::Message(packet)) => self.messages.write(
                time.instant,
                board,
                packet,
                catalog.message_level(notification.board, packet.id)?,
                threshold,
            ),
            Event::Received(Packet::Order(_)) => Ok(()),
        }
    }

    fn files_mut(&mut self) -> impl Iterator<Item = &mut CsvFile> {
        // Flatten the different registries so flushing has one error policy.
        self.data
            .files_mut()
            .chain(self.protections.files_mut())
            .chain(std::iter::once(&mut self.orders.file))
            .chain(std::iter::once(&mut self.messages.file))
    }

    fn rows_written(&self) -> u64 {
        self.data.rows_written
            + self.protections.rows_written
            + self.orders.rows_written
            + self.messages.rows_written
    }

    fn flush(&mut self) -> Vec<Error> {
        // A threshold of one skips clean files while flushing every dirty one.
        flush_files(self.files_mut(), 1)
    }

    fn close(self) -> Vec<Error> {
        // Consuming ownership prevents later writes. The helper attempts every
        // close even when one fails, returning all errors rather than stopping
        // at the first poisoned or unwritable file.
        close_files(
            self.data
                .into_files()
                .chain(self.protections.into_files())
                .chain(std::iter::once(self.orders.file))
                .chain(std::iter::once(self.messages.file)),
        )
    }
}

/// All recording state is local to this writer; observers receive snapshots.
struct Recording {
    session: Session,
    info: SessionInfo,
    files: SessionFiles,
    errors: Vec<String>,
}

impl Recording {
    fn remember(&mut self, errors: impl IntoIterator<Item = Error>) {
        for error in errors {
            let text = error_chain(&error);
            if !self.errors.contains(&text) {
                self.errors.push(text);
            }
        }
    }
}

struct Writer {
    run: BackendRun,
    input: mpsc::Receiver<ToLogging>,
    controls: mpsc::UnboundedReceiver<Control>,
    updates: watch::Sender<Status>,
    status: Status,
    catalog: Catalog,
    options: WriterOptions,
    active: Option<Recording>,
    next_id: u64,
}

enum Step {
    Control(Option<Control>),
    Input(Option<ToLogging>),
    Flush,
    Saturated,
}

/// The runtime is created and dropped on this OS thread. Its timer and channel
/// waits stay asynchronous, while synchronous file operations stay off the
/// application's Tokio worker threads.
pub(super) fn run(
    run: BackendRun,
    input: mpsc::Receiver<ToLogging>,
    controls: mpsc::UnboundedReceiver<Control>,
    updates: watch::Sender<Status>,
    catalog: Catalog,
    options: WriterOptions,
) {
    let _exit = ExitGuard(updates.clone());
    match tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
    {
        Ok(runtime) => runtime.block_on(
            Writer {
                run,
                input,
                controls,
                updates,
                catalog,
                options,
                status: Status::default(),
                active: None,
                next_id: 0,
            }
            .run(),
        ),
        Err(error) => {
            updates.send_replace(Status {
                phase: Phase::Closed,
                last_error: Some(format!("couldn't start the logging timer runtime: {error}")),
                ..Status::default()
            });
        }
    }
}

impl Writer {
    async fn run(mut self) {
        let mut timer = tokio::time::interval(self.options.flush_interval);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        timer.tick().await; // Consume the interval's immediate first tick.
        loop {
            self.observe_queue();
            let saturated = self.active.is_some()
                && self.status.metrics.queue_current == self.status.metrics.queue_capacity;
            // Controls win over data, including when input is full. recv is
            // cancellation-safe: an unselected branch does not steal a record.
            let step = tokio::select! {
                biased;
                command = self.controls.recv() => Step::Control(command),
                _ = std::future::ready(()), if saturated => Step::Saturated,
                _ = timer.tick() => Step::Flush,
                incoming = self.input.recv() => Step::Input(incoming),
            };
            match step {
                Step::Control(Some(Control::Play { selection, reply })) => {
                    let result = self.start(selection).await;
                    // Invalid selections never enter Starting and must not
                    // turn a rejected request into a recording failure.
                    if let Err(error) = &result
                        && self.status.phase == Phase::Starting
                    {
                        self.status.phase = Phase::Inactive;
                        self.status.last_error = Some(error_chain(error));
                        self.publish();
                    }
                    let _ = reply.send(result);
                }
                Step::Control(Some(Control::Stop { reason, at, reply })) => {
                    let report = self.stop(reason, at).await;
                    let _ = reply.send(checked_report(report));
                }
                Step::Control(Some(Control::Shutdown { at, reply })) => {
                    self.shutdown(at).await;
                    if let Some(reply) = reply {
                        let _ = reply.send(());
                    }
                    break;
                }
                Step::Control(None) | Step::Input(None) => {
                    self.shutdown(SystemTime::now()).await;
                    break;
                }
                Step::Saturated => {
                    self.stop(StopReason::Saturation, SystemTime::now()).await;
                }
                Step::Flush => {
                    if let Some(recording) = &mut self.active {
                        let errors = recording.files.flush();
                        if !errors.is_empty() {
                            recording.remember(errors);
                            self.stop(StopReason::WriteError, SystemTime::now()).await;
                        }
                    }
                    self.publish();
                }
                Step::Input(Some(incoming)) => {
                    if self.write(&incoming, None) {
                        self.stop(StopReason::WriteError, SystemTime::now()).await;
                    }
                }
            }
        }
    }

    async fn start(&mut self, selection: SessionSelection) -> Result<SessionInfo, Error> {
        if let Some(recording) = &self.active {
            return Ok(recording.info.clone());
        }
        selection.validate(&self.catalog)?;
        let id = SessionId(
            self.next_id
                .checked_add(1)
                .ok_or(Error::SessionIdExhausted)?,
        );
        self.next_id = id.0;
        // Clear only the finite inactive backlog. New arrivals are not allowed
        // to keep a start waiting forever, and older timestamps are also filtered.
        let pending = self.input.len();
        for _ in 0..pending {
            let Some(incoming) = self.input.recv().await else {
                break;
            };
            self.write(&incoming, None);
        }
        self.status.phase = Phase::Starting;
        self.status.last_error = None;
        self.publish();
        let session = self.run.prepare_session(&selection.selected_variables)?;
        let files = SessionFiles::open(session.directory(), &selection, &self.catalog)?;
        let info = SessionInfo {
            id,
            directory: session.directory().to_path_buf(),
            date: session.settings().date.clone(),
            time_unit: session.settings().time_unit,
        };
        self.active = Some(Recording {
            session,
            info: info.clone(),
            files,
            errors: Vec::new(),
        });
        self.status.phase = Phase::Recording;
        self.status.session = Some(info.clone());
        self.publish();
        Ok(info)
    }

    /// Returns true only for a write failure that requires an ordered stop.
    fn write(&mut self, incoming: &ToLogging, cutoff: Option<SystemTime>) -> bool {
        self.status.metrics.events_consumed += 1;
        let Some(recording) = &mut self.active else {
            self.status.metrics.skipped_events += 1;
            return false;
        };
        let at = match incoming {
            ToLogging::Received(notification) => notification.at,
            ToLogging::OrderSent { at, .. } => *at,
        };
        if cutoff.is_some_and(|cutoff| at > cutoff) {
            self.status.metrics.skipped_events += 1;
            return false;
        }
        let Ok(elapsed) = at.duration_since(recording.session.wall_origin()) else {
            self.status.metrics.skipped_events += 1;
            return false;
        };
        match self.catalog.validate(incoming) {
            Ok(false) => {
                self.status.metrics.skipped_events += 1;
                return false;
            }
            Err(error) => {
                self.status.metrics.invalid_events += 1;
                tracing::warn!(%error, "logging input could not be recorded");
                return false;
            }
            Ok(true) => {}
        }
        let rows_before = recording.files.rows_written();
        let result = jiff::Timestamp::try_from(at)
            .map_err(Error::from)
            .and_then(|wall_time| {
                recording.files.write(
                    RecordTime {
                        instant: recording.info.time_unit.convert(elapsed),
                        wall_time,
                    },
                    incoming,
                    self.options.flush_bytes,
                    &self.catalog,
                )
            });
        self.status.metrics.rows_written += recording.files.rows_written() - rows_before;
        if let Err(error) = result {
            recording.remember([error]);
            return true;
        }
        false
    }

    /// Drain the ready prefix observed at the stop boundary, never the
    /// continuously growing tail. Reception timestamps after the caller's
    /// cutoff are excluded from this session even if already queued.
    async fn stop(&mut self, reason: StopReason, cutoff: SystemTime) -> Option<StopReport> {
        if self.active.is_none() {
            return self.status.last_stop.clone();
        }
        self.status.phase = Phase::Stopping;
        self.publish();
        let pending = self.input.len();
        for _ in 0..pending {
            let Some(incoming) = self.input.recv().await else {
                break;
            };
            self.write(&incoming, Some(cutoff));
        }
        if let Some(Recording {
            info,
            files,
            mut errors,
            ..
        }) = self.active.take()
        {
            for error in files.close() {
                let text = error_chain(&error);
                if !errors.contains(&text) {
                    errors.push(text);
                }
            }
            let reason = if errors.is_empty() {
                reason
            } else {
                StopReason::WriteError
            };
            if let Some(error) = errors.first() {
                self.status.last_error = Some(error.clone());
            }
            self.status.last_stop = Some(StopReport {
                session: info,
                reason,
                errors,
            });
            self.status.phase = Phase::Inactive;
            self.status.session = None;
            self.publish();
        }
        self.status.last_stop.clone()
    }

    async fn shutdown(&mut self, cutoff: SystemTime) {
        // Closing prevents new sends. Existing ready records are still drained;
        // a normal session stop never closes this receiver.
        self.input.close();
        self.controls.close();
        self.stop(StopReason::Shutdown, cutoff).await;
        self.status.phase = Phase::Closed;
        self.publish();
    }

    fn observe_queue(&mut self) {
        let metrics = &mut self.status.metrics;
        metrics.queue_current = self.input.len();
        metrics.queue_capacity = self.input.max_capacity();
        metrics.queue_peak = metrics.queue_peak.max(metrics.queue_current);
    }

    fn publish(&mut self) {
        self.observe_queue();
        self.updates.send_replace(self.status.clone());
    }
}

fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        text.push_str(": ");
        text.push_str(&error.to_string());
        source = error.source();
    }
    text
}

/// Dropping pending control replies releases their callers on an unexpected
/// exit. The status signal records failure rather than claiming a clean drain.
struct ExitGuard(watch::Sender<Status>);

impl Drop for ExitGuard {
    fn drop(&mut self) {
        let mut status = self.0.borrow().clone();
        if status.phase != Phase::Closed {
            status.phase = Phase::Closed;
            status.last_error = Some("logging writer exited unexpectedly".into());
            self.0.send_replace(status);
        }
    }
}

#[cfg(test)]
mod tests;
