//! The communication between station's modules.
//!
//! Every module runs in its own task and only talks to the others through
//! queues. This module prepares every one of those queues, in one call
//! ([`channels`]), and routes what goes through them ([`spawn`]):
//!
//! - **towards the front**, the routing loop takes what `net` reports and
//!   every error, and hands it to `logging` and `pipeline`, reading errors
//!   first, then TCP, then UDP;
//! - **towards the boards**, two workers write the front's orders and the
//!   fault to TCP, so the routing loop never waits on a socket.
//!
//! The full design (the queues and their numbers, the error procedures,
//! how it stops, the contract with the other modules) is in
//! `event/README.md`; the numbers ①–⑧ below refer to its table.

mod fault;
mod orders;
mod policy;
mod router;

#[cfg(test)]
mod manual_tests;
#[cfg(test)]
mod tests;

pub use policy::full_message;

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use software_core::model::{BoardId, OrderPacket, PodData};
use software_core::net::tcp::BoardClients;
use software_core::net::{Notification, Reporter};
use software_core::protocol::Index;
use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};

use self::fault::FAULT_QUEUE;
use self::router::{Halt, Router, RouterEnds};

/// Queue sizes, fault policy and shutdown time limits.
///
/// Every size is clamped to at least 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventConfig {
    /// Slots in each of `net`'s error queues (①, one per transport).
    pub errors_queue: usize,
    /// Slots in ② (notices from station modules).
    pub notices_queue: usize,
    /// Slots in ③ (TCP notifications).
    pub tcp_queue: usize,
    /// Slots in ④ (UDP notifications). The only stretch of queue between the
    /// UDP socket and the routing loop, so the widest.
    pub udp_queue: usize,
    /// Slots in ⑤ (to `logging`).
    pub logging_queue: usize,
    /// Slots in ⑥ (to `pipeline`: everything but telemetry). Little traffic,
    /// and nothing on it may be lost: when it is full, the routing loop waits.
    pub pipeline_queue: usize,
    /// Slots in ⑨ (telemetry to `pipeline`). When it is full, the routing
    /// loop drops the front's copy instead of waiting (`logging` still gets
    /// it), so a slow front never slows down the backend.
    pub pipeline_data_queue: usize,
    /// Slots in ⑦ (orders from the front).
    pub orders_queue: usize,
    /// Send the fault a board sends to every other board as well.
    pub propagate_fault: bool,
    /// How long a fatal stop waits for the fault to be sent.
    pub fault_timeout: Duration,
    /// How long shutdown may take to forward buffered network notifications.
    pub drain_timeout: Duration,
}

impl Default for EventConfig {
    // Default config
    fn default() -> Self {
        Self {
            errors_queue: 16,
            notices_queue: 16,
            tcp_queue: 1024,
            udp_queue: 8192,
            logging_queue: 8192,
            pipeline_queue: 1024,
            pipeline_data_queue: 8192,
            orders_queue: 32,
            propagate_fault: true,
            fault_timeout: Duration::from_secs(2),
            drain_timeout: Duration::from_secs(2),
        }
    }
}

/// Something the operator is told: an error, or just news ("recording
/// started"). Its [`NoticeKind`] says which, and what the backend does about
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// When it happened.
    pub at: SystemTime,
    /// The board, if it concerns one.
    pub board: Option<BoardId>,
    /// How it is shown, and what it means for the backend.
    pub kind: NoticeKind,
    /// The text. For an error, the message with all its causes: "could not
    /// X: because Y: because Z" (see [`full_message`]).
    pub text: String,
}

impl Notice {
    /// A notice of something that happened now.
    pub fn now(kind: NoticeKind, board: Option<BoardId>, text: impl Into<String>) -> Self {
        Self {
            at: SystemTime::now(),
            board,
            kind,
            text: text.into(),
        }
    }
}

/// How a [`Notice`] is shown, and what it means for the backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// News, not an error: shown on the front as information; the backend
    /// keeps running.
    Info,
    /// Shown on the front as a warning; the backend keeps running.
    Warning,
    /// The fault is sent, it is shown on the front and the backend stops.
    Fatal,
    /// Only written to the trace: not shown, the backend keeps running.
    Silent,
}

/// What `logging` receives (⑤).
#[derive(Debug)]
pub enum ToLogging {
    /// A notification, TCP or UDP, as soon as it arrives. `pipeline` gets the
    /// same copy.
    Received(Arc<Notification>),
    /// An order TCP confirmed it wrote.
    OrderSent {
        /// When the write was confirmed.
        at: SystemTime,
        /// The board it was written to; `None` for the fault, which goes to
        /// every board.
        board: Option<BoardId>,
        /// The order.
        order: OrderPacket,
    },
}

/// What `pipeline` receives on ⑥: everything but telemetry, which goes on ⑨
/// ([`Channels::pipeline_data`]).
#[derive(Debug)]
pub enum ToPipeline {
    /// A notification that is not a data packet (connected, disconnected, a
    /// protection, a message), as soon as it arrives. `logging` gets the same
    /// copy.
    Received(Arc<Notification>),
    /// Something the operator is told, shown on the front as a message from
    /// the backend: as information, a warning or a fatal error, by its kind.
    Notice(Notice),
    /// An order the front sent that went out: shown on the front as a message
    /// from the backend.
    OrderSent {
        /// When the write was confirmed.
        at: SystemTime,
        /// The board it was written to; `None` for the fault, which goes to
        /// every board.
        board: Option<BoardId>,
        /// The order.
        order: OrderPacket,
    },
    /// An order the front sent that did not go out: shown on the front as a
    /// message from the backend, with the reason.
    OrderFailed {
        /// When it failed.
        at: SystemTime,
        /// The order.
        order: OrderPacket,
        /// Why.
        reason: String,
    },
}

/// Why `event` ended. `vehicle` reads it and shuts everything down in order.
#[derive(Debug)]
pub enum Stop {
    /// An explicit shutdown request was received.
    Requested,
    /// A fatal error, with the notice that told it: fault sent (or
    /// attempted), shown on the front.
    Fatal(Notice),
    /// `net`'s queues closed: UDP and TCP were stopped.
    NetGone,
}

/// The board's name for the operator, as the ADJ declares it, or its id if
/// the ADJ does not declare it.
fn board_name(pod_data: &PodData, board: BoardId) -> String {
    pod_data
        .board_name(board)
        .map_or_else(|| format!("{board:?}"), str::to_owned)
}

/// Every queue between modules, as [`channels`] hands them out.
#[derive(Debug)]
pub struct Channels {
    /// For `net::udp`: reports on ① and ④.
    pub udp: Reporter,
    /// For `net::tcp`: reports on ① and ③. Drop it if TCP is not started.
    pub tcp: Reporter,
    /// `event`'s own ends, for [`spawn`].
    pub event: EventEnds,
    /// ⑦, for websocket's order forwarder.
    pub orders: mpsc::Sender<OrderPacket>,
    /// ②, cloned for every station module that reports notices.
    pub notices: mpsc::Sender<Notice>,
    /// ⑤, for `logging`.
    pub logging: mpsc::Receiver<ToLogging>,
    /// ⑥, for `pipeline`: everything but telemetry.
    pub pipeline: mpsc::Receiver<ToPipeline>,
    /// ⑨, for `pipeline`: telemetry only, every notification a
    /// `Packet::Data`, the same copy `logging` gets. The routing loop drops
    /// the front's copy when it is full.
    pub pipeline_data: mpsc::Receiver<Arc<Notification>>,
}

/// `event`'s own ends of the queues: the reading side of ① ② ③ ④ ⑦ and the
/// writing side of ⑤ ⑥ ⑨. Only [`spawn`] opens it.
#[derive(Debug)]
pub struct EventEnds {
    /// ① ② ③ ④ ⑤ ⑥ ⑨: for the routing loop.
    router: RouterEnds,
    /// ⑦: for the orders worker.
    orders: mpsc::Receiver<OrderPacket>,
}

/// Creates every queue between modules. `vehicle` calls it once, before
/// spawning anything, and hands each end to whoever uses it.
///
/// `net`'s queues are built with `net`'s own [`Reporter::channels`], once per
/// transport: TCP and UDP each get their own notification queue, so that TCP
/// can be read first, and their own error queue.
pub fn channels(config: &EventConfig) -> Channels {
    let errors = config.errors_queue.max(1); //max(1) to avoid 0-capacity channels
    let tcp_capacity = config.tcp_queue.max(1);
    let udp_capacity = config.udp_queue.max(1);

    // Channel creation
    let (udp, udp_sinks) = Reporter::channels(udp_capacity, errors);
    let (tcp, tcp_sinks) = Reporter::channels(tcp_capacity, errors);
    let (notices_tx, notices_rx) = mpsc::channel(config.notices_queue.max(1));
    let (orders_tx, orders_rx) = mpsc::channel(config.orders_queue.max(1));
    let (logging_tx, logging_rx) = mpsc::channel(config.logging_queue.max(1));
    let (pipeline_tx, pipeline_rx) = mpsc::channel(config.pipeline_queue.max(1));
    let (pipeline_data_tx, pipeline_data_rx) = mpsc::channel(config.pipeline_data_queue.max(1));

    Channels {
        udp,
        tcp,
        event: EventEnds {
            router: RouterEnds {
                udp: udp_sinks,
                tcp: tcp_sinks,
                notices: notices_rx,
                logging: logging_tx,
                pipeline: pipeline_tx,
                pipeline_data: pipeline_data_tx,
                tcp_capacity,
                udp_capacity,
            },
            orders: orders_rx,
        },
        orders: orders_tx,
        notices: notices_tx,
        logging: logging_rx,
        pipeline: pipeline_rx,
        pipeline_data: pipeline_data_rx,
    }
}

/// Starts the routing loop and the two workers.
///
/// `pod_data` is only read for the boards' names, which the texts shown on
/// the front and written to the trace use; `index` identifies order destinations
/// and which protections and messages mean fault. Pass the same index used to
/// spawn `tcp`, so that sent orders are attributed to the actual destination.
///
/// Without a TCP client (`tcp: None`), every order fails with "TCP not
/// available" and the fault is only traced.
///
/// The returned task ends with the reason it stopped, once the workers have
/// been stopped too: by then every sender of ⑤ ⑥ ⑨ is gone, so `logging`
/// and `pipeline` finish what they have queued and end on their own.
pub fn spawn(
    config: EventConfig,
    ends: EventEnds,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
    tcp: Option<Arc<BoardClients>>,
) -> JoinHandle<Stop> {
    tokio::spawn(run(config, ends, pod_data, index, tcp, None))
}

/// Starts event with an explicit shutdown request from its owner.
///
/// Sending on `shutdown` stops dispatching orders and drains network notifications.
/// Dropping the sender without a request leaves normal routing in place.
pub fn spawn_with_shutdown(
    config: EventConfig,
    ends: EventEnds,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
    tcp: Option<Arc<BoardClients>>,
    shutdown: oneshot::Receiver<()>,
) -> JoinHandle<Stop> {
    tokio::spawn(run(config, ends, pod_data, index, tcp, Some(shutdown)))
}

/// The body of the task [`spawn`] starts: the routing loop (towards the
/// front) and the orders and fault workers (towards the boards).
///
/// Three tasks rather than one loop because writing to a socket can wait, and
/// the routing loop never must: while it waits, nobody reads `net`'s queues.
/// Returns why event stopped, once the workers have stopped too.
async fn run(
    config: EventConfig,
    ends: EventEnds,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
    tcp: Option<Arc<BoardClients>>,
    shutdown: Option<oneshot::Receiver<()>>,
) -> Stop {
    // ⑦ goes straight to the orders worker, so an order never queues behind
    // telemetry in the routing loop; everything else goes to the loop.
    let EventEnds {
        router: ends,
        orders: orders_rx,
    } = ends;

    // ⑧ never leaves event: its senders and its reader are all created here,
    // so it needs no place in `channels`, and no other module can ask for a
    // fault behind event's back.
    let (fault_tx, fault_rx) = mpsc::channel(FAULT_QUEUE);

    // One set, so that both workers can be stopped together at the end.
    let mut workers = JoinSet::new();
    workers.spawn(fault::run(
        fault_rx,
        tcp.clone(), // the same client (an `Arc`), not a second connection
        ends.logging.clone(),
        ends.pipeline.clone(),
        pod_data.clone(), // for the boards' names in its messages
    ));
    let (stop_orders, orders_shutdown) = oneshot::channel();
    let orders_task = workers.spawn(orders::run(
        orders_rx,
        orders_shutdown,
        tcp,
        index.clone(),
        fault_tx.clone(), // order id 0 is the fault: passed on to the fault worker
        ends.logging.clone(),
        ends.pipeline.clone(),
    ));

    // The loop keeps the original ⑧ sender, for the faults event decides on.
    let mut router = Router::new(config, pod_data, index, ends, fault_tx);

    let halt = tokio::select! {
        biased;
        () = async {
            if let Some(shutdown) = shutdown
                && shutdown.await.is_ok()
            {
                return;
            }
            std::future::pending::<()>().await;
        } => Err(Halt::Requested),
        result = router.route() => result,
    };
    // Let an active write finish before a fatal broadcast can use its socket.
    let _ = stop_orders.send(());
    if matches!(halt, Err(Halt::Requested)) {
        orders_task.abort();
    }
    // `finish` takes the router by value: when it returns, its ends of
    // ⑤ ⑥ ⑧ ⑨ are dropped (⑨ has no other sender).
    let stop = router.finish(halt).await;

    // The workers would never end on their own (⑦ and ⑧ stay open), and their
    // clones of ⑤ ⑥ would keep `logging` and `pipeline` waiting forever.
    // Stopping them closes ⑤ ⑥, so those two finish what is queued and end.
    workers.shutdown().await;
    stop
}
