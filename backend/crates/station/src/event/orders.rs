//! The orders worker: takes the front's orders (⑦) one at a time and writes
//! them to TCP, so that the routing loop never waits on a socket.

use std::sync::Arc;
use std::time::SystemTime;

use software_core::model::{BoardId, OrderPacket, PacketType};
use software_core::net::tcp::{BoardClients, SendError};
use software_core::protocol::Index;
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, info, warn};

use super::fault::{FAULT_ID, FaultRequest};
use super::{ToLogging, ToPipeline, full_message};

/// The reason given for every order when no TCP client is running.
pub(super) const TCP_NOT_AVAILABLE: &str = "TCP not available";

/// Runs the worker until its queue closes (or `event` stops it).
///
/// - An order with id 0 is the fault: it goes to the fault worker (⑧), which
///   tells the front how it went.
/// - Any other order is written and waited for before the next one is
///   taken. Written: it goes to `logging` (⑤) and to `pipeline` (⑥), which
///   shows it on the front. Not written: it goes to `pipeline` with the
///   reason, and to the trace.
pub(super) async fn run(
    mut orders: mpsc::Receiver<OrderPacket>,
    mut shutdown: oneshot::Receiver<()>,
    tcp: Option<Arc<BoardClients>>,
    index: Arc<Index>,
    fault: mpsc::Sender<FaultRequest>,
    logging: mpsc::Sender<ToLogging>,
    pipeline: mpsc::Sender<ToPipeline>,
) {
    loop {
        let order = tokio::select! {
            biased;
            _ = &mut shutdown => {
                debug!("orders worker stopped: shutdown requested");
                break;
            }
            order = orders.recv() => order,
        };
        let Some(order) = order else {
            debug!("orders worker stopped: the front's order queue is closed");
            break;
        };
        if order.id == FAULT_ID {
            info!("the front asked for the fault");
            if fault.send(FaultRequest::FromFront { order }).await.is_err() {
                break;
            }
            continue;
        }

        let outcome = match &tcp {
            Some(tcp) => send_order(tcp, &index, order.clone())
                .await
                .map_err(|error| full_message(&error)),
            None => Err(TCP_NOT_AVAILABLE.to_string()),
        };

        // Stamped once the outcome is known: "sent" means written.
        let at = SystemTime::now();
        let delivered = match outcome {
            Ok(board) => {
                debug!(id = ?order.id, board = ?board, values = order.values.len(), "order sent");
                let board = Some(board);
                let logged = ToLogging::OrderSent {
                    at,
                    board,
                    order: order.clone(),
                };
                let shown = ToPipeline::OrderSent { at, board, order };
                logging.send(logged).await.is_ok() && pipeline.send(shown).await.is_ok()
            }
            Err(reason) => {
                warn!(id = ?order.id, %reason, "order not sent");
                pipeline
                    .send(ToPipeline::OrderFailed { at, order, reason })
                    .await
                    .is_ok()
            }
        };

        // Nobody left to tell: event is stopping.
        if !delivered {
            break;
        }
    }
}

/// Resolve the destination for reporting; TCP still validates and routes the write.
/// Both lookups use the same immutable index supplied by the application.
async fn send_order(
    tcp: &BoardClients,
    index: &Index,
    order: OrderPacket,
) -> Result<BoardId, SendError> {
    let board = index
        .packet(order.id)
        .filter(|definition| matches!(&definition.packet_type, PacketType::Order(_)))
        .ok_or(SendError::UnknownId(order.id))?
        .board;
    tcp.send(order).await?;
    Ok(board)
}
