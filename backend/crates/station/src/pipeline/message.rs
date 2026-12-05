use std::time::SystemTime;

use super::timestamp;
use crate::event::{Notice, NoticeKind};
use crate::payload::{BackendMessage, MessageUpdate};
use software_core::model::{
    AdjId, BoardId, MessageLevel, MessagePacket, OrderPacket, PacketType, PodData,
};
use software_core::protocol::Index;
use tracing::warn;

/// Order id 0: the fault, sent to every board.
const FAULT_ID: AdjId = AdjId(0);

/// The board's name as the ADJ declares it, or its id if the ADJ does not
/// declare it (the same fallback `event` uses).
pub(super) fn board_name(pod_data: &PodData, board: BoardId) -> String {
    pod_data
        .board_name(board)
        .map_or_else(|| format!("{board:?}"), str::to_owned)
}

/// The order's name as the ADJ declares it, or its numeric id if the ADJ
/// does not declare it.
fn order_name(index: &Index, order: AdjId) -> String {
    index
        .packet(order)
        .map_or_else(|| order.0.to_string(), |def| def.name.clone())
}

/// Converts a board's free-text [`MessagePacket`] into a `message/update`
/// payload, resolving its level from the ADJ [`Index`].
pub(super) fn from_board_message(
    board: BoardId,
    at: SystemTime,
    message: &MessagePacket,
    pod_data: &PodData,
    index: &Index,
) -> MessageUpdate {
    let kind = match index.packet(message.id).map(|def| &def.packet_type) {
        Some(PacketType::Message(level)) => *level,
        Some(_) => {
            warn!(
                id = message.id.0,
                "message packet id does not map to PacketType::Message"
            );
            MessageLevel::Info
        }
        None => {
            warn!(id = message.id.0, "unknown message packet id in index");
            MessageLevel::Info
        }
    };

    MessageUpdate {
        kind,
        payload: message.message.clone(),
        board: board_name(pod_data, board),
        origin: message.origin.clone(),
        name: kind.name().to_owned(),
        timestamp: timestamp::from_short(at, message.timestamp),
    }
}

/// Converts a [`Notice`] into a `backend/message` payload, keeping its kind:
/// `Info` as info, `Warning` as warning, `Fatal` as fault. Returns `None` for
/// [`NoticeKind::Silent`], which is never shown on the front.
pub(super) fn from_notice(notice: Notice, pod_data: &PodData) -> Option<BackendMessage> {
    let kind = match notice.kind {
        NoticeKind::Info => MessageLevel::Info,
        NoticeKind::Warning => MessageLevel::Warning,
        NoticeKind::Fatal => MessageLevel::Fault,
        NoticeKind::Silent => return None,
    };

    Some(BackendMessage::new(
        kind,
        notice.board.map(|board| board_name(pod_data, board)),
        notice.text,
        timestamp::from_system_time(notice.at),
    ))
}

/// Builds the informational `backend/message` confirming that TCP wrote an
/// order. `board` is `None` for the fault, which goes to every board.
pub(super) fn from_order_sent(
    at: SystemTime,
    board: Option<BoardId>,
    order: &OrderPacket,
    pod_data: &PodData,
    index: &Index,
) -> BackendMessage {
    let name = order_name(index, order.id);
    let text = match board {
        Some(_) => format!("Order {name} sent"),
        None => format!("Order {name} sent to every board"),
    };

    BackendMessage::new(
        MessageLevel::Info,
        board.map(|board| board_name(pod_data, board)),
        text,
        timestamp::from_system_time(at),
    )
}

/// Builds the warning `backend/message` explaining why an order did not go
/// out. The board is the one the ADJ assigns to the order; none for the fault.
pub(super) fn from_order_failed(
    at: SystemTime,
    order: &OrderPacket,
    reason: &str,
    pod_data: &PodData,
    index: &Index,
) -> BackendMessage {
    let board = if order.id == FAULT_ID {
        None
    } else {
        index
            .packet(order.id)
            .map(|def| board_name(pod_data, def.board))
    };

    BackendMessage::new(
        MessageLevel::Warning,
        board,
        format!("Order {} not sent: {reason}", order_name(index, order.id)),
        timestamp::from_system_time(at),
    )
}
