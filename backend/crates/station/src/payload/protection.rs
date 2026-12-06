use super::{
    MessageTimestamp, TopicPayload,
    serialize::{serialize_adj_id, serialize_value},
};
use serde::Serialize;

use software_core::model::{AdjId, ProtectionPacket, Value};

/// Payload of `protection/update`: the triggered id, measured value and time.
///
/// Protections travel only on this topic, never on `message/update`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProtectionUpdate {
    /// Compound ID used to look up the protection definition in the ADJ catalog.
    #[serde(serialize_with = "serialize_adj_id")]
    pub id: AdjId,
    /// Value that triggered the protection, serialized as a JSON primitive.
    #[serde(serialize_with = "serialize_value")]
    pub value: Value,
    /// When it triggered, in the same calendar format as `message/update`.
    pub timestamp: MessageTimestamp,
}

impl TopicPayload for ProtectionUpdate {
    const TOPIC: &'static str = "protection/update";
}

impl ProtectionUpdate {
    /// Takes the id and value from the packet. The packet's `ShortTimestamp`
    /// has no date, so the publisher builds `timestamp` from it and the receive
    /// date, as it does for `message/update`.
    pub fn new(packet: ProtectionPacket, timestamp: MessageTimestamp) -> Self {
        Self {
            id: packet.id,
            value: packet.value,
            timestamp,
        }
    }
}
