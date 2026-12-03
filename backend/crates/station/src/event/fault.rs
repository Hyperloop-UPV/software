//! The fault worker: sends the fault (order id 0) to every board, once per
//! request, every time it is asked. When the operator asked for it, the front
//! is told how it went, as for any order.

use std::sync::Arc;
use std::time::SystemTime;

use software_core::model::{AdjId, OrderPacket, PodData};
use software_core::net::tcp::BoardClients;
use tokio::sync::{mpsc, oneshot};
use tracing::{error, info, warn};

use super::orders::TCP_NOT_AVAILABLE;
use super::{Problem, ProblemKind, ToLogging, ToPipeline, board_name};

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

/// Why the fault did not reach every board.
enum Undelivered {
    /// There is no TCP client.
    NoTcp,
    /// Some boards did not get it: the text names them.
    Missed(String),
}

impl Undelivered {
    fn reason(self) -> String {
        match self {
            Undelivered::NoTcp => TCP_NOT_AVAILABLE.to_string(),
            Undelivered::Missed(text) => text,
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
        match request {
            FaultRequest::Automatic { done } => {
                match send_fault(tcp, &pod_data).await {
                    Ok(()) => info!("fault sent to every board"),
                    Err(Undelivered::NoTcp) => {
                        warn!("the fault was not sent to the boards: {TCP_NOT_AVAILABLE}");
                    }
                    Err(Undelivered::Missed(text)) => {
                        error!(%text);
                        // A fault that only half landed is exactly what the
                        // operator has to know.
                        let problem = Problem::now(ProblemKind::Shown, None, text);
                        let _ = pipeline.send(ToPipeline::Problem(problem)).await;
                    }
                }
                if let Some(done) = done {
                    // The one waiting may have given up already (its time limit).
                    let _ = done.send(());
                }
            }
            FaultRequest::FromFront { order } => {
                let outcome = send_fault(tcp, &pod_data).await;
                let at = SystemTime::now();
                match outcome {
                    Ok(()) => {
                        info!("fault sent to every board, as the front asked");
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
                    }
                    Err(undelivered) => {
                        let reason = undelivered.reason();
                        warn!(%reason, "the fault the front asked for did not go out");
                        let failed = ToPipeline::OrderFailed { at, order, reason };
                        let _ = pipeline.send(failed).await;
                    }
                }
            }
        }
    }
}

/// Sends the fault to every board.
async fn send_fault(tcp: Option<&BoardClients>, pod_data: &PodData) -> Result<(), Undelivered> {
    let tcp = tcp.ok_or(Undelivered::NoTcp)?;
    tcp.broadcast_fault().await.map_err(|unreached| {
        let names: Vec<String> = unreached
            .0
            .iter()
            .map(|&board| board_name(pod_data, board))
            .collect();
        Undelivered::Missed(format!(
            "the fault did not reach these boards: {}",
            names.join(", ")
        ))
    })
}
