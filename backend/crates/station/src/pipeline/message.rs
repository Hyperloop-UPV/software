use std::time::SystemTime;

use super::timestamp;
use crate::event::{Problem, ProblemKind};
use crate::payload::{MessagePayload, MessageUpdate};
use software_core::model::{MessageLevel, AdjId, BoardId, MessagePacket, OrderPacket, PacketType, PodData};
use software_core::protocol::Index;
use tracing::warn;

/// Looks up a board's human-readable name from [`PodData`], falling back to
/// `"board-<id>"` if the ID is absent.
pub(super) fn board_name(pod_data: &PodData, board: BoardId) -> String {
    // `map_or_else` evaluates the fallback closure lazily so `"board-<id>"` is
    // only allocated when the lookup misses.
    pod_data
        .boards
        .get(&board)
        .map_or_else(|| format!("board-{}", board.0), |b| b.name.clone())
}

/// Converts a board's free-text [`MessagePacket`] into a frontend
/// [`MessageUpdate`], resolving severity from the ADJ [`Index`].
pub(super) fn from_board_message(
    board: BoardId,
    at: SystemTime,
    message: &MessagePacket,
    pod_data: &PodData,
    index: &Index,
) -> MessageUpdate {
    let kind = match index.packet(message.id) {
        Some(def) => match def.packet_type {
            PacketType::Message(level) => MessageLevel::from(level),
            _ => {
                warn!(
                    id = message.id.0,
                    "message packet id does not map to PacketType::Message"
                );
                MessageLevel::Info
            }
        },
        None => {
            warn!(id = message.id.0, "unknown message packet id in index");
            MessageLevel::Info
        }
    };

    let name = if message.origin.is_empty() {
        message.id.0.to_string()
    } else {
        message.origin.clone()
    };

    MessageUpdate {
        kind,
        payload: MessagePayload::Text(message.message.clone()),
        board: board_name(pod_data, board),
        origin: String::new(),
        name,
        timestamp: timestamp::from_short(at, message.timestamp),
    }
}

/// Converts a backend [`Problem`] into a [`MessageUpdate`], returning `None`
/// for [`ProblemKind::Silent`] problems that should not be shown on the front.
pub(super) fn from_problem(problem: Problem, pod_data: &PodData) -> Option<MessageUpdate> {
    let kind = match problem.kind {
        ProblemKind::Shown => MessageLevel::Warning,
        ProblemKind::Fatal => MessageLevel::Fault,
        ProblemKind::Silent => return None,
    };

    let board = problem
        .board
        .map_or_else(|| "backend".to_string(), |id| board_name(pod_data, id));

    Some(MessageUpdate {
        kind,
        payload: MessagePayload::Text(problem.text),
        board,
        origin: String::new(),
        name: "backend".to_string(),
        timestamp: timestamp::from_system_time(problem.at),
    })
}

/// Builds an informational [`MessageUpdate`] confirming that TCP wrote an
/// order. Uses `"all"` as the board label for broadcast fault orders (`None`).
pub(super) fn from_order_sent(
    at: SystemTime,
    board: Option<BoardId>,
    order: OrderPacket,
    pod_data: &PodData,
) -> MessageUpdate {
    let board_label = board.map_or_else(|| "all".to_string(), |id| board_name(pod_data, id));

    MessageUpdate {
        kind: MessageLevel::Info,
        payload: MessagePayload::Text(format!("Order {} sent", order.id.0)),
        board: board_label,
        origin: String::new(),
        name: order.id.0.to_string(),
        timestamp: timestamp::from_system_time(at),
    }
}

/// Builds a warning [`MessageUpdate`] explaining why an order failed to send.
/// Resolves the target board from the ADJ [`Index`], or `"all"` for fault ID 0.
pub(super) fn from_order_failed(
    at: SystemTime,
    order: OrderPacket,
    reason: String,
    pod_data: &PodData,
    index: &Index,
) -> MessageUpdate {
    // Order ID 0 is the reserved broadcast fault order targeting every board.
    let board_label = if order.id == AdjId(0) {
        "all".to_string()
    } else if let Some(def) = index.packet(order.id) {
        board_name(pod_data, def.board)
    } else {
        "backend".to_string()
    };

    MessageUpdate {
        kind: MessageLevel::Warning,
        payload: MessagePayload::Text(reason),
        board: board_label,
        origin: String::new(),
        name: order.id.0.to_string(),
        timestamp: timestamp::from_system_time(at),
    }
}
