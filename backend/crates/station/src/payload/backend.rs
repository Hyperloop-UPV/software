use super::{MessageTimestamp, TopicPayload, serialize::serialize_message_level};
use serde::Serialize;
use software_core::model::MessageLevel;

/// Payload of `backend/message`: a message the backend itself produces for the
/// operator, such as a problem it detected.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackendMessage {
    /// Severity, written with the ADJ's name for the level, as in
    /// `message/update`: `"fault"`, `"warning"`, `"info"` or `"panic"`.
    #[serde(serialize_with = "serialize_message_level")]
    pub kind: MessageLevel,
    /// Name of the board it concerns; `null` when it concerns no single board
    /// or the board is not known.
    pub board: Option<String>,
    /// The message, with all its causes.
    pub text: String,
    /// When it happened, in the same calendar format as `message/update`.
    pub timestamp: MessageTimestamp,
}

impl TopicPayload for BackendMessage {
    const TOPIC: &'static str = "backend/message";
}

impl BackendMessage {
    /// A message from the backend, about `board` if it concerns a single one.
    pub fn new(
        kind: MessageLevel,
        board: Option<String>,
        text: impl Into<String>,
        timestamp: MessageTimestamp,
    ) -> Self {
        Self {
            kind,
            board,
            text: text.into(),
            timestamp,
        }
    }
}
