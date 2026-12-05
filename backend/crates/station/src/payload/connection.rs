use super::TopicPayload;
use serde::Serialize;
use std::collections::HashMap;

/// Payload of `connection/update`, keyed by board name.
/// Boards remain in the snapshot with `isConnected: false` after a disconnect.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ConnectionUpdate(pub HashMap<String, Connection>);

impl From<HashMap<String, Connection>> for ConnectionUpdate {
    fn from(boards: HashMap<String, Connection>) -> Self {
        Self(boards)
    }
}

impl TopicPayload for ConnectionUpdate {
    const TOPIC: &'static str = "connection/update";
}

/// Whether a board is connected to the backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    /// Board name, also used as the key in `ConnectionUpdate`.
    pub name: String,
    /// Current connection state.
    pub is_connected: bool,
}
