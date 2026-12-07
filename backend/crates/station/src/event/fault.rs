//! The fault worker: sends the fault (order id 0) to every board, once per
//! request, every time it is asked. When the operator asked for it, the front
//! is told how it went, as for any order.
//!
//! A board that is not connected is not a failure: there is nothing to write
//! to, and the front already shows it disconnected. Only a write that was
//! tried and not confirmed is a warning for the operator.

use std::sync::Arc;
use std::time::SystemTime;

use software_core::model::{AdjId, BoardId, OrderPacket, PodData};
use software_core::net::tcp::{BoardClients, Unreachable};
use tokio::sync::{mpsc, oneshot};
use tracing::{error, info, warn};

use super::orders::TCP_NOT_AVAILABLE;
use super::{Notice, NoticeKind, ToLogging, ToPipeline, board_name};

/// The fault's id on the wire: what a board sends when it detects an error,
/// and what the backend sends to every board to put the pod in fault.
pub(super) const FAULT_ID: AdjId = AdjId(0);

/// Slots in the fault requests queue (⑧). Requests are rare; a full queue
/// means faults are already waiting to go out, so the routing loop drops a
/// board's request rather than wait (see `Router::propagate_fault`).
pub(super) const FAULT_QUEUE: usize = 8;

/// A request to send the fault.
#[derive(Debug)]
pub(super) enum FaultRequest {
    /// The backend's own decision: a fatal error, or a board's fault when
    /// `propagate_fault` is on.
    Automatic {
        /// Told once the fault has gone out (or failed to): the routing loop
        /// waits on it before stopping on a fatal error.
        done: Option<oneshot::Sender<()>>,
    },
    /// The operator asked for it from the front (order id 0).
    FromFront {
        /// The order as it came from the front.
        order: OrderPacket,
    },
}

/// The reason given for the front's fault when no board is connected.
pub(super) const NO_BOARD_CONNECTED: &str = "no board is connected";

/// How the fault went out to the boards.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Delivery {
    /// At least one board got it: for the front, the order was sent.
    pub(super) reached_any: bool,
    /// Boards that were not connected, by name: nothing was written to them.
    pub(super) offline: Vec<String>,
    /// Boards whose write was tried and not confirmed, by name: they may not
    /// have it.
    pub(super) failed: Vec<String>,
}

impl Delivery {
    /// Reads what [`BoardClients::broadcast_fault`] said, with the boards'
    /// names.
    pub(super) fn new(result: Result<(), Unreachable>, pod_data: &PodData) -> Self {
        let names = |boards: Vec<BoardId>| {
            boards
                .into_iter()
                .map(|board| board_name(pod_data, board))
                .collect()
        };
        match result {
            Ok(()) => Delivery {
                reached_any: true,
                offline: Vec::new(),
                failed: Vec::new(),
            },
            Err(Unreachable {
                sent,
                offline,
                failed,
            }) => Delivery {
                reached_any: !sent.is_empty(),
                offline: names(offline),
                failed: names(failed),
            },
        }
    }

    /// What the operator has to know: the boards whose write failed. A fault
    /// that only half landed is exactly that.
    pub(super) fn warning(&self) -> Option<String> {
        (!self.failed.is_empty()).then(|| {
            format!(
                "the fault did not reach these boards: {}",
                self.failed.join(", ")
            )
        })
    }

    /// Why nothing went out, when no board got it.
    pub(super) fn reason(&self) -> String {
        self.warning()
            .unwrap_or_else(|| NO_BOARD_CONNECTED.to_string())
    }

    /// Written to the trace, whatever the front is told.
    fn trace(&self) {
        let offline = self.offline.join(", ");
        let failed = self.failed.join(", ");
        match (
            self.reached_any,
            self.offline.is_empty() && self.failed.is_empty(),
        ) {
            (true, true) => info!("fault sent to every board"),
            (true, false) => {
                info!(not_connected = %offline, %failed, "fault sent, not to every board")
            }
            (false, _) => warn!(not_connected = %offline, %failed, "the fault reached no board"),
        }
    }
}

/// Runs the worker until its queue closes (or `event` stops it).
///
/// Requests are sent one at a time, in the order they arrive: one that
/// arrives while the fault is being sent waits behind it.
///
/// It never stops on its own when `logging` or `pipeline` are gone: that is
/// exactly when a fatal stop still needs it to send the fault.
pub(super) async fn run(
    mut requests: mpsc::Receiver<FaultRequest>,
    tcp: Option<Arc<BoardClients>>,
    logging: mpsc::Sender<ToLogging>,
    pipeline: mpsc::Sender<ToPipeline>,
    pod_data: Arc<PodData>,
) {
    let tcp = tcp.as_deref();
    while let Some(request) = requests.recv().await {
        let delivery = send_fault(tcp, &pod_data).await;
        match request {
            FaultRequest::Automatic { done } => {
                match &delivery {
                    None => warn!("the fault was not sent to the boards: {TCP_NOT_AVAILABLE}"),
                    Some(delivery) => {
                        delivery.trace();
                        warn_failed(delivery, &pipeline).await;
                    }
                }
                if let Some(done) = done {
                    // The one waiting may have given up already (its time limit).
                    let _ = done.send(());
                }
            }
            FaultRequest::FromFront { order } => {
                let at = SystemTime::now();
                match delivery {
                    Some(delivery) if delivery.reached_any => {
                        delivery.trace();
                        let logged = ToLogging::OrderSent {
                            at,
                            board: None,
                            order: order.clone(),
                        };
                        let _ = logging.send(logged).await;
                        let shown = ToPipeline::OrderSent {
                            at,
                            board: None,
                            order,
                        };
                        let _ = pipeline.send(shown).await;
                        warn_failed(&delivery, &pipeline).await;
                    }
                    delivery => {
                        let reason = delivery.map_or_else(
                            || TCP_NOT_AVAILABLE.to_string(),
                            |delivery| delivery.reason(),
                        );
                        warn!(%reason, "the fault the front asked for did not go out");
                        let failed = ToPipeline::OrderFailed { at, order, reason };
                        let _ = pipeline.send(failed).await;
                    }
                }
            }
        }
    }
}

/// Sends the fault to every board. `None` when there is no TCP client.
async fn send_fault(tcp: Option<&BoardClients>, pod_data: &PodData) -> Option<Delivery> {
    let tcp = tcp?;
    Some(Delivery::new(tcp.broadcast_fault().await, pod_data))
}

/// Shows the boards whose write failed, if any, as a warning.
async fn warn_failed(delivery: &Delivery, pipeline: &mpsc::Sender<ToPipeline>) {
    if let Some(text) = delivery.warning() {
        error!(%text);
        let notice = Notice::now(NoticeKind::Warning, None, text);
        let _ = pipeline.send(ToPipeline::Notice(notice)).await;
    }
}
