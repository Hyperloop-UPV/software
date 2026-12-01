//! The routing loop: everything towards the front.
//!
//! Reads ① ② ③ ④ in fixed order (errors, problems, TCP, UDP), hands every
//! notification to `logging` and `pipeline` (⑤ ⑥), decides what each error
//! and each board fault means with [`super::policy`], and asks the fault
//! worker (⑧) for the fault. It never writes to a socket itself, so it never
//! waits on one.

use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::Arc;

use software_core::model::{BoardId, PodData};
use software_core::net::{ErrorReport, Notification, Sinks};
use software_core::protocol::Index;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, timeout, timeout_at};
use tracing::{debug, error, warn};

use super::fault::FaultRequest;
use super::policy::{self, Action};
use super::{
    EventConfig, Problem, ProblemKind, Stop, ToLogging, ToPipeline, board_name, full_message,
};

/// The routing loop's ends of the queues: the reading side of ① ② ③ ④ and
/// the writing side of ⑤ ⑥.
#[derive(Debug)]
pub(super) struct RouterEnds {
    /// ① and ④: UDP's errors and notifications.
    pub(super) udp: Sinks,
    /// ① and ③: TCP's errors and notifications.
    pub(super) tcp: Sinks,
    /// ②: problems from station modules.
    pub(super) problems: mpsc::Receiver<Problem>,
    /// ⑤: to `logging`. The workers get clones.
    pub(super) logging: mpsc::Sender<ToLogging>,
    /// ⑥: to `pipeline`. The workers get clones.
    pub(super) pipeline: mpsc::Sender<ToPipeline>,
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
    Fatal(Problem),
    Gone(Consumer),
}

/// What one round of the `select!` got.
enum Step {
    NetError(Transport, Option<ErrorReport>),
    Problem(Option<Problem>),
    Notification(Transport, Option<Notification>),
}

/// Which input queues are still open. A closed queue answers "closed"
/// instantly, every time, so it is no longer watched: in fixed order it would
/// win every round and hide the queues below it.
#[derive(Debug, Clone, Copy)]
struct Open {
    udp_errors: bool,
    tcp_errors: bool,
    problems: bool,
    tcp_notifications: bool,
    udp_notifications: bool,
}

impl Default for Open {
    fn default() -> Self {
        Self {
            udp_errors: true,
            tcp_errors: true,
            problems: true,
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
    problems: mpsc::Receiver<Problem>,
    logging: mpsc::Sender<ToLogging>,
    pipeline: mpsc::Sender<ToPipeline>,
    fault: mpsc::Sender<FaultRequest>,
    open: Open,
    tcp_capacity: usize,
    udp_capacity: usize,
    /// The boards (or unknown source addresses) whose fault was already shown.
    faults_shown: HashSet<FaultSource>,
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
            problems: ends.problems,
            logging: ends.logging,
            pipeline: ends.pipeline,
            fault,
            open: Open::default(),
            tcp_capacity: ends.tcp_capacity,
            udp_capacity: ends.udp_capacity,
            faults_shown: HashSet::new(),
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
                problem = self.problems.recv(), if open.problems => Step::Problem(problem),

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
                Step::Problem(None) => {
                    self.open.problems = false;
                    Ok(())
                }
                Step::Problem(Some(problem)) => self.on_problem(problem).await,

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

    /// Completes shutdown and drops the routing loop's channels.
    pub(super) async fn finish(mut self, halt: Result<(), Halt>) -> Stop {
        match halt {
            Ok(()) => Stop::NetGone,
            Err(Halt::Requested) => {
                self.close_network();
                self.drain_with_timeout().await;
                Stop::Requested
            }
            Err(Halt::Fatal(problem)) => self.stop_fatal(problem).await,
            Err(Halt::Gone(consumer)) => self.stop_consumer_gone(consumer).await,
        }
    }

    fn close_network(&mut self) {
        for sinks in [&mut self.tcp, &mut self.udp] {
            sinks.errors.close();
            sinks.notifications.close();
        }
    }

    /// Sends a notification to both consumers, as one shared copy.
    async fn forward(&self, notification: Notification) -> Result<(), Consumer> {
        let shared = Arc::new(notification);

        // Sent to logging
        self.logging
            .send(ToLogging::Received(shared.clone()))
            .await
            .map_err(|_| Consumer::Logging)?;

        // Send to pipeline,
        self.pipeline
            .send(ToPipeline::Received(shared))
            .await
            .map_err(|_| Consumer::Pipeline)
    }

    /// Handles a network error: classifies it, shows it if it has to, and
    async fn on_net_error(&mut self, report: ErrorReport) -> Result<(), Halt> {
        //
        let action = policy::classify(&report.error);
        let source = policy::source(&report.error);
        let board = source.board;

        // A UDP error's message names the address, not the board: put the
        // board's name in front.
        let mut text = full_message(&report.error);
        if let (Some(board), Some(_)) = (board, source.ip) {
            text = format!("{}: {text}", board_name(&self.pod_data, board));
        }

        let kind = match action {
            Action::Fatal => ProblemKind::Fatal,
            Action::Silent => ProblemKind::Silent,
            Action::Show | Action::BoardFault => ProblemKind::Shown,
        };

        // Defines the problem to show, or to send with the fault if it is fatal.
        let problem = Problem {
            at: report.at,
            board,
            kind,
            text,
        };

        // What to do with it: show it, send the fault, or just trace it.
        match action {
            Action::Fatal => Err(Halt::Fatal(problem)),
            Action::BoardFault => self.on_board_fault(problem, source.ip).await,
            Action::Show => self.show(problem).await.map_err(Halt::Gone),
            Action::Silent => {
                self.trace_silent(&problem);
                Ok(())
            }
        }
    }

    async fn on_problem(&mut self, problem: Problem) -> Result<(), Halt> {
        match policy::for_problem(problem.kind) {
            Action::Fatal => Err(Halt::Fatal(problem)),
            Action::Silent => {
                self.trace_silent(&problem);
                Ok(())
            }
            Action::Show | Action::BoardFault => self.show(problem).await.map_err(Halt::Gone),
        }
    }

    /// Procedure 1: written to the trace, and nothing else.
    fn trace_silent(&self, problem: &Problem) {
        let board = problem.board.map(|board| board_name(&self.pod_data, board));
        warn!(board = ?board, problem = %problem.text, "problem not shown on the front");
    }

    /// A fault (packet id 0) a board sent: sent to every board each time.
    ///
    /// It arrives as an error, not as a notification, so the front only sees
    /// it if it is shown here: the first one from each board is, repeats
    /// are not. Unknown UDP boards are distinguished by source address.
    async fn on_board_fault(&mut self, problem: Problem, ip: Option<IpAddr>) -> Result<(), Halt> {
        let board = problem.board.map_or_else(
            || "an unknown board".to_string(),
            |board| board_name(&self.pod_data, board),
        );
        self.propagate_fault(&board);

        let source = problem
            .board
            .map(FaultSource::Board)
            .or_else(|| ip.map(FaultSource::Address));
        let first = source.is_none_or(|source| self.faults_shown.insert(source));
        if first {
            warn!(fault = %problem.text, "first fault from this board");
            self.show(problem).await.map_err(Halt::Gone)?;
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

    // sends to pipelne a Problem
    async fn show(&self, problem: Problem) -> Result<(), Consumer> {
        self.pipeline
            .send(ToPipeline::Problem(problem))
            .await
            .map_err(|_| Consumer::Pipeline)
    }

    /// Procedure 3: send the fault, show the problem, pass on what was
    /// already queued, stop.
    ///
    /// The fault is asked for first, since it has to reach the boards as soon
    /// as possible; the rest happens while the fault worker writes it, and the
    /// loop only stops once it has gone out.
    async fn stop_fatal(mut self, problem: Problem) -> Stop {
        error!(problem = %problem.text, "fatal error, stopping");
        let deadline = Instant::now() + self.config.fault_timeout;
        let fault_sent = self.ask_for_fault(deadline).await;

        let pipeline_alive = self.show_until(problem.clone(), deadline).await;
        self.wait_for_fault(fault_sent, deadline).await;
        // Closing the receivers cancels TCP. Keep them open until the attempt ends.
        self.close_network();
        if pipeline_alive {
            // Errors are read first, so this one has overtaken the data that
            // arrived just before it: pass that on before stopping. If a
            // consumer stops meanwhile, there is nothing left to do with it.
            self.drain_with_timeout().await;
        }

        Stop::Fatal(problem)
    }

    /// `logging` or `pipeline` stopped: nothing is recorded, or nothing is
    /// shown. Fatal, without draining.
    async fn stop_consumer_gone(self, consumer: Consumer) -> Stop {
        let text = match consumer {
            Consumer::Logging => "logging stopped: nothing is being recorded",
            Consumer::Pipeline => "pipeline stopped: nothing reaches the front",
        };
        let problem = Problem::now(ProblemKind::Fatal, None, text);
        error!(problem = %problem.text, "fatal error, stopping");
        let deadline = Instant::now() + self.config.fault_timeout;
        let fault_sent = self.ask_for_fault(deadline).await;

        if consumer == Consumer::Logging {
            self.show_until(problem.clone(), deadline).await;
        }

        self.wait_for_fault(fault_sent, deadline).await;
        Stop::Fatal(problem)
    }

    async fn show_until(&self, problem: Problem, deadline: Instant) -> bool {
        match timeout_at(deadline, self.show(problem)).await {
            Ok(result) => result.is_ok(),
            Err(_) => {
                warn!("pipeline did not accept the fatal problem before shutdown");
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
