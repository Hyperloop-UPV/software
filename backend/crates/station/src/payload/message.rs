use super::{ProtectionPayload, TopicPayload, serialize::serialize_message_level};
use serde::Serialize;
use software_core::model::{MessageLevel, Severity};

/// Payload of `message/update`, preserving the legacy event envelope.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MessageUpdate {
    /// Event severity, in the legacy JSON field `kind`, written with the ADJ's
    /// name for the level: `"fault"`, `"warning"`, `"info"` or `"panic"`.
    #[serde(serialize_with = "serialize_message_level")]
    pub kind: MessageLevel,
    /// Text or protection details.
    pub payload: MessagePayload,
    /// Name of the board that produced the event.
    pub board: String,
    /// Where on the board the message was produced, as the board sends it in
    /// the packet's `origin` field, such as a source file. Empty for messages
    /// the backend produces itself, such as order notices and protections.
    pub origin: String,
    /// Display name of the event; order-sent notices use the order id as text.
    pub name: String,
    /// Original RTC fields, without a timezone conversion.
    pub timestamp: MessageTimestamp,
}

impl TopicPayload for MessageUpdate {
    const TOPIC: &'static str = "message/update";
}

/// Both message shapes accepted by the existing frontend.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum MessagePayload {
    /// An informational notice or a board's free-text message.
    Text(String),
    /// Protection details, as published on `message/update` by Go.
    Protection(ProtectionPayload),
}

/// The message level that shows a triggered protection of this severity.
pub fn protection_level(severity: Severity) -> MessageLevel {
    match severity {
        Severity::Fault => MessageLevel::Fault,
        Severity::Warning => MessageLevel::Warning,
    }
}

/// Calendar timestamp used by `message/update`, `protection/update` and
/// `backend/message`.
///
/// The event publisher supplies the date. The board's `ShortTimestamp`
/// contains only the time of day and a raw subsecond byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MessageTimestamp {
    /// Second of the minute.
    pub second: u8,
    /// Minute of the hour.
    pub minute: u8,
    /// Hour of the day.
    pub hour: u8,
    /// Day of the month.
    pub day: u8,
    /// Month of the year.
    pub month: u8,
    /// Calendar year.
    pub year: u16,
}
