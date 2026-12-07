//! The routing loop: everything towards the front.
//!
//! Reads ① ② ③ ④ in fixed order (errors, notices, TCP, UDP), hands every
//! notification to `logging` and `pipeline` (⑤, and ⑥ or ⑨ for telemetry),
//! decides what each error
//! and each board fault means with [`super::policy`], and asks the fault
//! worker (⑧) for the fault. It never writes to a socket itself, so it never
//! waits on one.

use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use software_core::model::{BoardId, Packet, PodData};
use software_core::net::{ErrorReport, Event, Notification, Sinks};
use software_core::protocol::Index;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, timeout, timeout_at};
use tracing::{debug, error, info, warn};

use super::fault::FaultRequest;
use super::policy::{self, Action};
use super::{
    EventConfig, Notice, NoticeKind, Stop, ToLogging, ToPipeline, board_name, full_message,
};

/// The routing loop's ends of the queues: the reading side of ① ② ③ ④ and
/// the writing side of ⑤ ⑥ ⑨.
#[derive(Debug)]
pub(super) struct RouterEnds {
    /// ① and ④: UDP's errors and notifications.
    pub(super) udp: Sinks,
    /// ① and ③: TCP's errors and notifications.
    pub(super) tcp: Sinks,
    /// ②: notices from station modules.
    pub(super) notices: mpsc::Receiver<Notice>,
    /// ⑤: to `logging`. The workers get clones.
    pub(super) logging: mpsc::Sender<ToLogging>,
    /// ⑥: to `pipeline`, everything but telemetry. The workers get clones.
    pub(super) pipeline: mpsc::Sender<ToPipeline>,
    /// ⑨: telemetry to `pipeline`. Only the routing loop has it.
    pub(super) pipeline_data: mpsc::Sender<Arc<Notification>>,
    /// Capacity of ③: how much a fatal stop drains at most.
    pub(super) tcp_capacity: usize,
    /// Capacity of ④: how much a fatal stop drains at most.
    pub(super) udp_capacity: usize,
}

/// Which transport a notification queue belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Tcp,
    Udp,
}

/// Prefer board identity across transports; keep unknown UDP sources separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FaultSource {
    Board(BoardId),
    Address(IpAddr),
}

/// A consumer of the routing loop that has stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Consumer {
    Logging,
    Pipeline,
}

/// Why the routing loop has to stop, before it does it.
#[derive(Debug)]
pub(super) enum Halt {
    Requested,
    Fatal(Notice),
    Gone(Consumer),
}

/// What one round of the `select!` got.
enum Step {
    NetError(Transport, Option<ErrorReport>),
    Notice(Option<Notice>),
    Notification(Transport, Option<Notification>),
}

/// Which input queues are still open. A closed queue answers "closed"
/// instantly, every time, so it is no longer watched: in fixed order it would
/// win every round and hide the queues below it.
#[derive(Debug, Clone, Copy)]
struct Open {
    udp_errors: bool,
    tcp_errors: bool,
    notices: bool,
    tcp_notifications: bool,
    udp_notifications: bool,
}

impl Default for Open {
    fn default() -> Self {
        Self {
            udp_errors: true,
            tcp_errors: true,
            notices: true,
            tcp_notifications: true,
            udp_notifications: true,
        }
    }
}

impl Open {
    /// Whether any of `net`'s four queues is still open. The loop only ends
    /// once all four are closed, so an error queued just before its
    /// transport stopped is never lost.
    fn net(&self) -> bool {
        self.udp_errors || self.tcp_errors || self.tcp_notifications || self.udp_notifications
    }
}

/// The routing loop's state.
pub(super) struct Router {
    config: EventConfig,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
    udp: Sinks,
    tcp: Sinks,
    notices: mpsc::Receiver<Notice>,
    logging: mpsc::Sender<ToLogging>,
    pipeline: mpsc::Sender<ToPipeline>,
    pipeline_data: mpsc::Sender<Arc<Notification>>,
    fault: mpsc::Sender<FaultRequest>,
    open: Open,
    tcp_capacity: usize,
    udp_capacity: usize,
    /// The boards (or unknown source addresses) whose fault was already shown.
    faults_shown: HashSet<FaultSource>,
    /// Data packets whose front copy was dropped since ⑨ last had room.
    dropped_data: u64,
}

impl Router {
    /// A routing loop over `ends`, that asks for the fault on `fault` (⑧).
    /// `pod_data` is only read for the boards' names, `index` for which
    /// protections and messages mean fault.
    pub(super) fn new(
        config: EventConfig,
        pod_data: Arc<PodData>,
        index: Arc<Index>,
        ends: RouterEnds,
        fault: mpsc::Sender<FaultRequest>,
    ) -> Self {
        Self {
            config,
            pod_data,
            index,
            udp: ends.udp,
            tcp: ends.tcp,
            notices: ends.notices,
            logging: ends.logging,
            pipeline: ends.pipeline,
            pipeline_data: ends.pipeline_data,
            fault,
            open: Open::default(),
            tcp_capacity: ends.tcp_capacity,
            udp_capacity: ends.udp_capacity,
            faults_shown: HashSet::new(),
            dropped_data: 0,
        }
    }

    /// Routes input until the network stops or a fatal condition is found.
    pub(super) async fn route(&mut self) -> Result<(), Halt> {
        loop {
            // If all four of `net`'s queues are closed, the loop ends: it has nothing left to do.
            if !self.open.net() {
                return Ok(());
            }

            let open = self.open;
            // Fixed order: errors, then TCP, then UDP.
            let step = tokio::select! {
                biased;
                // UDP has more priority than TCP, since TCP won't be sent if UDP is down: a UDP error is more urgent.
                report = self.udp.errors.recv(), if open.udp_errors => {
                    Step::NetError(Transport::Udp, report)
                }
                report = self.tcp.errors.recv(), if open.tcp_errors => {
                    Step::NetError(Transport::Tcp, report)
                }
                notice = self.notices.recv(), if open.notices => Step::Notice(notice),

                // Then notifications after errrors
                notification = self.tcp.notifications.recv(), if open.tcp_notifications => {
                    Step::Notification(Transport::Tcp, notification)
                }
                notification = self.udp.notifications.recv(), if open.udp_notifications => {
                    Step::Notification(Transport::Udp, notification)
                }
                else => return Ok(()),
            };

            // handle of the error
            let handled = match step {
                // Errors
                Step::NetError(Transport::Udp, None) => {
                    self.open.udp_errors = false;
                    Ok(())
                }
                Step::NetError(Transport::Tcp, None) => {
                    self.open.tcp_errors = false;
                    Ok(())
                }
                Step::NetError(_, Some(report)) => self.on_net_error(report).await,
                Step::Notice(None) => {
                    self.open.notices = false;
                    Ok(())
                }
                Step::Notice(Some(notice)) => self.on_notice(notice).await,

                // Notifications empty
                Step::Notification(Transport::Tcp, None) => {
                    self.open.tcp_notifications = false;
                    Ok(())
                }
                Step::Notification(Transport::Udp, None) => {
                    self.open.udp_notifications = false;
                    Ok(())
                }

                // Notifications with content
                Step::Notification(_, Some(notification)) => {
                    // Before forwarding: asking for the fault never waits,
                    // forwarding may (a full ⑤ or ⑥).
                    if policy::is_board_fault(&notification.event, &self.index) {
                        let board = board_name(&self.pod_data, notification.board);
                        self.propagate_fault(&board);
                    }
                    self.forward(notification).await.map_err(Halt::Gone)
                }
            };

            handled?;
        }
    }

    /// Completes the stop and says why: takes the router by value, so its
    /// ends of ⑤ ⑥ ⑧ ⑨ are dropped when it returns.
    pub(super) async fn finish(mut self, halt: Result<(), Halt>) -> Stop {
        match halt {
            Ok(()) => Stop::NetGone,
            Err(Halt::Requested) => {
                self.close_network();
                self.drain_with_timeout().await;
                Stop::Requested
            }
            Err(Halt::Fatal(notice)) => self.stop_fatal(notice).await,
            Err(Halt::Gone(consumer)) => self.stop_consumer_gone(consumer).await,
        }
    }

    fn close_network(&mut self) {
        for sinks in [&mut self.tcp, &mut self.udp] {
            sinks.errors.close();
            sinks.notifications.close();
        }
    }

    /// Sends a notification to both consumers, as one shared copy: to
    /// `logging` always, waiting for room; to `pipeline` on ⑨ if it is
    /// telemetry, on ⑥ otherwise.
    async fn forward(&mut self, notification: Notification) -> Result<(), Consumer> {
        let shared = Arc::new(notification);

        // Logging first, so it has its copy whatever happens to the front's.
        self.logging
            .send(ToLogging::Received(shared.clone()))
            .await
            .map_err(|_| Consumer::Logging)?;

        if matches!(shared.event, Event::Received(Packet::Data(_))) {
            return self.forward_data(shared);
        }
        self.pipeline
            .send(ToPipeline::Received(shared))
            .await
            .map_err(|_| Consumer::Pipeline)
    }

    /// Hands a data packet to `pipeline` on ⑨ without ever waiting: when ⑨
    /// is full the front is behind, and its copy is dropped (`logging`
    /// already has it) instead of slowing down everything upstream.
    ///
    /// Traces only when it starts dropping and when ⑨ has room again, with
    /// how many were dropped: no timer and no allocation per packet.
    fn forward_data(&mut self, shared: Arc<Notification>) -> Result<(), Consumer> {
        match self.pipeline_data.try_send(shared) {
            Ok(()) => {
                if self.dropped_data > 0 {
                    info!(
                        dropped = self.dropped_data,
                        "pipeline caught up: the front gets telemetry again"
                    );
                    self.dropped_data = 0;
                }
                Ok(())
            }
            Err(TrySendError::Full(_)) => {
                if self.dropped_data == 0 {
                    warn!(
                        "pipeline is behind: dropping the front's copy of telemetry \
                         (logging still gets it)"
                    );
                }
                self.dropped_data = self.dropped_data.saturating_add(1);
                Ok(())
            }
            Err(TrySendError::Closed(_)) => Err(Consumer::Pipeline),
        }
    }

    /// Handles a network error: classifies it, shows it if it has to, and
    async fn on_net_error(&mut self, report: ErrorReport) -> Result<(), Halt> {
        //
        let action = policy::classify(&report.error);
        let source = policy::source(&report.error);
        let board = source.board;

        // Transport errors leave the board out of their text (UDP's names the
        // address): put the board's name in front.
        let mut text = full_message(&report.error);
        if let Some(board) = board {
            text = format!("{}: {text}", board_name(&self.pod_data, board));
        }

        debug!(?action, board = ?board, ip = ?source.ip, error = %text, "net error classified");
        let kind = match action {
            Action::Fatal => NoticeKind::Fatal,
            Action::Silent => NoticeKind::Silent,
            Action::Show | Action::BoardFault => NoticeKind::Warning,
        };

        // Defines the notice to show, or to send with the fault if it is fatal.
        let notice = Notice {
            at: report.at,
            board,
            kind,
            text,
        };

        // What to do with it: show it, send the fault, or just trace it.
        match action {
            Action::Fatal => Err(Halt::Fatal(notice)),
            Action::BoardFault => self.on_board_fault(notice, source.ip).await,
            Action::Show => self.show(notice).await.map_err(Halt::Gone),
            Action::Silent => {
                self.trace_silent(&notice);
                Ok(())
            }
        }
    }

    async fn on_notice(&mut self, notice: Notice) -> Result<(), Halt> {
        let action = policy::for_notice(notice.kind);
        debug!(?action, kind = ?notice.kind, board = ?notice.board, notice = %notice.text,
            "notice classified");
        match action {
            Action::Fatal => Err(Halt::Fatal(notice)),
            Action::Silent => {
                self.trace_silent(&notice);
                Ok(())
            }
            Action::Show | Action::BoardFault => self.show(notice).await.map_err(Halt::Gone),
        }
    }

    /// Procedure 1: written to the trace, and nothing else.
    fn trace_silent(&self, notice: &Notice) {
        let board = notice.board.map(|board| board_name(&self.pod_data, board));
        warn!(board = ?board, notice = %notice.text, "notice not shown on the front");
    }

    /// A fault (packet id 0) a board sent: sent to every board each time.
    ///
    /// It arrives as an error, not as a notification, so the front only sees
    /// it if it is shown here: the first one from each board is, repeats
    /// are not (`net` already traces them, rate-limited). Unknown UDP boards
    /// are told apart by source address.
    async fn on_board_fault(&mut self, notice: Notice, ip: Option<IpAddr>) -> Result<(), Halt> {
        let board = notice.board.map_or_else(
            || "an unknown board".to_string(),
            |board| board_name(&self.pod_data, board),
        );
        self.propagate_fault(&board);

        let source = notice
            .board
            .map(FaultSource::Board)
            .or_else(|| ip.map(FaultSource::Address));
        let first = source.is_none_or(|source| self.faults_shown.insert(source));
        if first {
            warn!(fault = %notice.text, "first fault from this board");
            self.show(notice).await.map_err(Halt::Gone)?;
        }
        Ok(())
    }

    /// A board is in fault: sends the fault to every board, if
    /// `propagate_fault` is on. Every time, like any fault that arrives.
    fn propagate_fault(&self, board: &str) {
        if !self.config.propagate_fault {
            return;
        }
        // Never waits: if ⑧ is full, faults are already waiting to go out.
        let request = FaultRequest::Automatic { done: None };
        match self.fault.try_send(request) {
            Ok(()) => warn!(board, "fault from a board: sending it to every board"),
            Err(error) => debug!(board, %error, "fault request not queued"),
        }
    }

    // sends to pipelne a Notice
    async fn show(&self, notice: Notice) -> Result<(), Consumer> {
        self.pipeline
            .send(ToPipeline::Notice(notice))
            .await
            .map_err(|_| Consumer::Pipeline)
    }

    /// Procedure 3: send the fault, show the notice, pass on what was
    /// already queued, stop.
    ///
    /// The fault is asked for first, since it has to reach the boards as soon
    /// as possible; the rest happens while the fault worker writes it, and the
    /// loop only stops once it has gone out.
    async fn stop_fatal(mut self, notice: Notice) -> Stop {
        error!(notice = %notice.text, "fatal error, stopping");
        let deadline = self.fault_deadline();
        let fault_sent = self.ask_for_fault(deadline).await;

        let pipeline_alive = self.show_until(notice.clone(), deadline).await;
        self.wait_for_fault(fault_sent, deadline).await;
        // Closing the receivers cancels TCP. Keep them open until the attempt ends.
        self.close_network();
        if pipeline_alive {
            // Errors are read first, so this one has overtaken the data that
            // arrived just before it: pass that on before stopping. If a
            // consumer stops meanwhile, there is nothing left to do with it.
            self.drain_with_timeout().await;
        }

        Stop::Fatal(notice)
    }

    /// `logging` or `pipeline` stopped: nothing is recorded, or nothing is
    /// shown. Fatal, without draining.
    async fn stop_consumer_gone(self, consumer: Consumer) -> Stop {
        let text = match consumer {
            Consumer::Logging => "logging stopped: nothing is being recorded",
            Consumer::Pipeline => "pipeline stopped: nothing reaches the front",
        };
        let notice = Notice::now(NoticeKind::Fatal, None, text);
        error!(notice = %notice.text, "fatal error, stopping");
        let deadline = self.fault_deadline();
        let fault_sent = self.ask_for_fault(deadline).await;

        if consumer == Consumer::Logging {
            self.show_until(notice.clone(), deadline).await;
        }

        self.wait_for_fault(fault_sent, deadline).await;
        Stop::Fatal(notice)
    }

    /// When a fatal stop gives up on the fault: [`EventConfig::fault_timeout`]
    /// from now. A timeout too large to represent has no practical end, so it
    /// saturates instead of panicking.
    fn fault_deadline(&self) -> Instant {
        const FAR_FUTURE: Duration = Duration::from_secs(86_400 * 365 * 30);
        let now = Instant::now();
        now.checked_add(self.config.fault_timeout)
            .unwrap_or_else(|| now + FAR_FUTURE)
    }

    async fn show_until(&self, notice: Notice, deadline: Instant) -> bool {
        match timeout_at(deadline, self.show(notice)).await {
            Ok(result) => result.is_ok(),
            Err(_) => {
                warn!("pipeline did not accept the fatal notice before shutdown");
                false
            }
        }
    }

    async fn drain_with_timeout(&mut self) {
        if timeout(self.config.drain_timeout, self.drain())
            .await
            .is_err()
        {
            warn!("network notifications did not finish draining before shutdown");
        }
    }

    /// Passes on what is already in ③ and ④, at most their capacity each, so
    /// that it cannot chase a queue that keeps filling up.
    async fn drain(&mut self) -> Result<(), Consumer> {
        for transport in [Transport::Tcp, Transport::Udp] {
            let limit = match transport {
                Transport::Tcp => self.tcp_capacity,
                Transport::Udp => self.udp_capacity,
            };
            for _ in 0..limit {
                let queue = match transport {
                    Transport::Tcp => &mut self.tcp.notifications,
                    Transport::Udp => &mut self.udp.notifications,
                };
                let Ok(notification) = queue.try_recv() else {
                    break;
                };
                self.forward(notification).await?;
            }
        }
        Ok(())
    }

    /// Asks the fault worker for the fault, without waiting for it to go out:
    /// only for room in ⑧, and no later than `deadline`. Returns what tells
    /// once it has gone out, or `None` if it could not be asked for.
    async fn ask_for_fault(&self, deadline: Instant) -> Option<oneshot::Receiver<()>> {
        let (done_tx, done_rx) = oneshot::channel();
        let request = FaultRequest::Automatic {
            done: Some(done_tx),
        };
        match tokio::time::timeout_at(deadline, self.fault.send(request)).await {
            Ok(Ok(())) => Some(done_rx),
            _ => {
                warn!("the fault could not be asked for; stopping without it");
                None
            }
        }
    }

    /// Waits until the fault asked for has gone out, no later than `deadline`
    /// ([`EventConfig::fault_timeout`] after it was asked for).
    async fn wait_for_fault(&self, fault_sent: Option<oneshot::Receiver<()>>, deadline: Instant) {
        let Some(fault_sent) = fault_sent else {
            return;
        };
        if !matches!(timeout_at(deadline, fault_sent).await, Ok(Ok(()))) {
            warn!(
                timeout = ?self.config.fault_timeout,
                "the fault was not confirmed in time; stopping anyway"
            );
        }
    }
}
