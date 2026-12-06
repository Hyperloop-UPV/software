use super::{TopicPayload, serialize::serialize_message_level};
use serde::Serialize;
use software_core::model::MessageLevel;

/// Payload of `message/update`: a message a board sent.
///
/// Only board messages travel on this topic. Protections have their own
/// topic, `protection/update`, and messages the backend produces itself go on
/// `backend/message`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MessageUpdate {
    /// Severity, in the legacy JSON field `kind`, written with the ADJ's
    /// name for the level: `"fault"`, `"warning"`, `"info"` or `"panic"`.
    #[serde(serialize_with = "serialize_message_level")]
    pub kind: MessageLevel,
    /// The message's text, as the board sent it.
    pub payload: String,
    /// Name of the board that sent the message.
    pub board: String,
    /// Where on the board the message was produced, as the board sends it in
    /// the packet's `origin` field, such as a source file.
    pub origin: String,
    /// Display name of the message.
    pub name: String,
    /// Original RTC fields, without a timezone conversion.
    pub timestamp: MessageTimestamp,
}

impl TopicPayload for MessageUpdate {
    const TOPIC: &'static str = "message/update";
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
