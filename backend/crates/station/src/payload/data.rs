use super::{
    TopicPayload,
    serialize::{serialize_adj_id, serialize_adj_id_keys},
};
use serde::Serialize;
use software_core::model::AdjId;
use std::collections::HashMap;

/// Latest telemetry per packet for `podData/update`, keyed by the packet's ADJ id,
/// a decimal string key in JSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct DataUpdate(
    #[serde(serialize_with = "serialize_adj_id_keys")] pub HashMap<AdjId, DataPacketUpdate>,
);

impl From<HashMap<AdjId, DataPacketUpdate>> for DataUpdate {
    fn from(packets: HashMap<AdjId, DataPacketUpdate>) -> Self {
        Self(packets)
    }
}

impl TopicPayload for DataUpdate {
    const TOPIC: &'static str = "podData/update";
}

/// Current telemetry and statistics for one packet.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataPacketUpdate {
    /// ADJ packet id, serialized as a number.
    #[serde(serialize_with = "serialize_adj_id")]
    pub id: AdjId,
    /// Number of packets received under this id.
    pub count: u64,
    /// Averaged interval between packets, in the legacy timestamp's units.
    pub cycle_time: u64,
    /// Updates keyed by the measurement's ADJ id, a decimal string key in JSON.
    #[serde(serialize_with = "serialize_adj_id_keys")]
    pub measurement_updates: HashMap<AdjId, MeasurementUpdate>,
}

/// Numeric measurements carry statistics. Booleans and enum names use JSON primitives.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum MeasurementUpdate {
    /// Numeric measurement and its moving average.
    Numeric {
        /// Most recently received value.
        last: f64,
        /// Moving average of the received values.
        average: f64,
    },
    /// Most recently received boolean.
    Boolean(bool),
    /// Most recently received enum variant.
    Enum(String),
}
