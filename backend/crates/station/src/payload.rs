//! JSON payloads for station's frontend topics.
//!
//! Each model describes the `payload` inside a `{topic, payload}` message.
//! Payloads the backend sends implement `TopicPayload`, which names their topic
//! and builds the complete message.
//! Serde adapters define the frontend JSON representation for shared domain types.
//! See `websocket/payload/README.md` for the wire shapes and examples.

use serde::Serialize;

mod backend;
mod connection;
mod data;
mod message;
mod order;
mod protection;
mod serialize;

pub use backend::BackendMessage;
pub use connection::{Connection, ConnectionUpdate};
pub use data::{DataPacketUpdate, DataUpdate, MeasurementUpdate};
pub use message::{MessagePayload, MessageTimestamp, MessageUpdate, protection_level};
pub use order::{OrderField, OrderSend};
pub use protection::{ProtectionPayload, ProtectionUpdate};

/// Payload of `logger/enable`: the requested recording state.
pub type LoggerEnable = bool;

/// Payload of `logger/response`: the actual recording state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct LoggerResponse(pub bool);

impl From<bool> for LoggerResponse {
    fn from(recording: bool) -> Self {
        Self(recording)
    }
}

impl TopicPayload for LoggerResponse {
    const TOPIC: &'static str = "logger/response";
}

/// Payload of `logger/variables`: selected measurement names.
pub type LoggerVariables = Vec<String>;

/// A payload the backend sends to the frontend on its own topic.
///
/// Implementors only name their topic; `to_message` builds the message.
pub trait TopicPayload: Serialize {
    /// Wire name of the topic, such as `connection/update`.
    const TOPIC: &'static str;

    /// Serializes `{"topic": TOPIC, "payload": self}` in a single pass.
    fn to_message(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&Envelope {
            topic: Self::TOPIC,
            payload: self,
        })
    }
}

/// The `{topic, payload}` message the frontend reads, borrowing the payload.
#[derive(Serialize)]
struct Envelope<'a, T: ?Sized> {
    topic: &'static str,
    payload: &'a T,
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::json;
    use software_core::model::{
        AdjId, MessageLevel, ProtectionPacket, Severity, ShortTimestamp, Value,
    };

    use super::*;

    /// Parses what `to_message` produces, so tests compare JSON values rather than text.
    fn message(payload: &impl TopicPayload) -> Result<serde_json::Value, serde_json::Error> {
        serde_json::from_str(&payload.to_message()?)
    }

    /// The documented example files are the wire contract: compare field by field.
    fn assert_matches_example(
        payload: &impl TopicPayload,
        example: &str,
    ) -> Result<(), serde_json::Error> {
        let example: serde_json::Value = serde_json::from_str(example)?;
        assert_eq!(message(payload)?, example);
        Ok(())
    }

    /// The calendar time of `example/protection.json` and `example/backend_message.json`.
    const TIME: MessageTimestamp = MessageTimestamp {
        second: 6,
        minute: 30,
        hour: 12,
        day: 24,
        month: 11,
        year: 2026,
    };

    #[test]
    fn connection_update_matches_its_example() -> Result<(), serde_json::Error> {
        let update = ConnectionUpdate(HashMap::from([
            (
                "LCU".to_owned(),
                Connection {
                    name: "LCU".into(),
                    is_connected: true,
                },
            ),
            (
                "HVBMS".to_owned(),
                Connection {
                    name: "HVBMS".into(),
                    is_connected: false,
                },
            ),
        ]));
        assert_matches_example(&update, include_str!("payload/example/connection.json"))
    }

    #[test]
    fn data_update_matches_its_example() -> Result<(), serde_json::Error> {
        let packet = |id, count, measurement, value| {
            (
                id,
                DataPacketUpdate {
                    id,
                    count,
                    cycle_time: 100_000_000,
                    measurement_updates: HashMap::from([(measurement, value)]),
                },
            )
        };
        let update = DataUpdate(HashMap::from([
            packet(
                AdjId(936),
                124,
                AdjId(3000),
                MeasurementUpdate::Numeric {
                    last: 35.5,
                    average: 35.0,
                },
            ),
            packet(
                AdjId(1201),
                58,
                AdjId(3001),
                MeasurementUpdate::Boolean(true),
            ),
            packet(
                AdjId(1202),
                58,
                AdjId(3002),
                MeasurementUpdate::Enum("Operational".into()),
            ),
        ]));
        assert_matches_example(&update, include_str!("payload/example/data.json"))
    }

    #[test]
    fn logger_response_matches_its_example() -> Result<(), serde_json::Error> {
        assert_matches_example(
            &LoggerResponse(true),
            include_str!("payload/example/logger_response.json"),
        )
    }

    #[test]
    fn message_update_matches_its_example() -> Result<(), serde_json::Error> {
        let message = MessageUpdate {
            kind: MessageLevel::Info,
            payload: MessagePayload::Text("Order Sent".into()),
            board: "LCU".into(),
            origin: String::new(),
            name: "1001".into(),
            timestamp: MessageTimestamp {
                second: 5,
                minute: 30,
                hour: 12,
                day: 24,
                month: 11,
                year: 2026,
            },
        };
        assert_matches_example(&message, include_str!("payload/example/message.json"))
    }

    #[test]
    fn protection_update_matches_its_example() -> Result<(), serde_json::Error> {
        let protection = ProtectionUpdate {
            id: AdjId(11192),
            value: Value::Number(105.5),
            timestamp: TIME,
        };
        assert_matches_example(&protection, include_str!("payload/example/protection.json"))
    }

    #[test]
    fn backend_message_matches_its_example() -> Result<(), serde_json::Error> {
        let message = BackendMessage {
            kind: MessageLevel::Fault,
            board: Some("HVSCU".into()),
            text: "HVSCU: could not send the keep-alive: connection reset by peer".into(),
            timestamp: TIME,
        };
        assert_matches_example(
            &message,
            include_str!("payload/example/backend_message.json"),
        )
    }

    #[test]
    fn initial_states_are_an_empty_object_or_false() -> Result<(), serde_json::Error> {
        assert_eq!(
            message(&ConnectionUpdate::default())?,
            json!({"topic": "connection/update", "payload": {}})
        );
        assert_eq!(
            message(&DataUpdate::default())?,
            json!({"topic": "podData/update", "payload": {}})
        );
        assert_eq!(
            message(&LoggerResponse::default())?,
            json!({"topic": "logger/response", "payload": false})
        );
        Ok(())
    }

    #[test]
    fn message_protection_details_have_their_own_kind_and_data() -> Result<(), serde_json::Error> {
        let details = |payload| MessageUpdate {
            kind: MessageLevel::Fault,
            payload: MessagePayload::Protection(payload),
            board: "HVBMS".into(),
            origin: String::new(),
            name: "cell_temperature".into(),
            timestamp: MessageTimestamp {
                second: 6,
                minute: 30,
                hour: 12,
                day: 24,
                month: 11,
                year: 2026,
            },
        };

        let out_of_bounds = message(&details(ProtectionPayload::OutOfBounds {
            bounds: [json!(10), json!(90)],
            value: json!(95.5),
        }))?;
        // The outer kind is the severity; the inner kind is the condition.
        assert_eq!(out_of_bounds["payload"]["kind"], "fault");
        assert_eq!(
            out_of_bounds["payload"]["payload"],
            json!({"kind": "OUT_OF_BOUNDS", "data": {"bounds": [10, 90], "value": 95.5}})
        );

        let error_handler = message(&details(ProtectionPayload::ErrorHandler(
            "stack overflow".into(),
        )))?;
        assert_eq!(
            error_handler["payload"]["payload"],
            json!({"kind": "ERROR_HANDLER", "data": "stack overflow"})
        );
        Ok(())
    }

    #[test]
    fn protection_values_keep_their_json_type() -> Result<(), serde_json::Error> {
        for (value, expected) in [
            (Value::Number(1.5), json!(1.5)),
            (Value::Bool(true), json!(true)),
            (Value::Enum("Fault".into()), json!("Fault")),
        ] {
            let protection = ProtectionUpdate {
                id: AdjId(1),
                value,
                timestamp: TIME,
            };
            assert_eq!(message(&protection)?["payload"]["value"], expected);
        }
        Ok(())
    }

    #[test]
    fn protection_update_takes_id_and_value_from_the_packet() {
        let packet = ProtectionPacket {
            id: AdjId(11192),
            timestamp: ShortTimestamp {
                hour: 12,
                minute: 30,
                second: 6,
                subsecond: 0,
            },
            value: Value::Bool(false),
        };
        let update = ProtectionUpdate::new(packet.clone(), TIME);
        assert_eq!(update.id, packet.id);
        assert_eq!(update.value, packet.value);
        assert_eq!(update.timestamp, TIME);
    }

    #[test]
    fn message_kind_is_the_adj_name_of_the_level() -> Result<(), serde_json::Error> {
        for (level, name) in [
            (MessageLevel::Fault, "fault"),
            (MessageLevel::Warning, "warning"),
            (MessageLevel::Info, "info"),
            (MessageLevel::Panic, "panic"),
        ] {
            let update = MessageUpdate {
                kind: level,
                payload: MessagePayload::Text("text".into()),
                board: "LCU".into(),
                origin: String::new(),
                name: "name".into(),
                timestamp: MessageTimestamp {
                    second: 0,
                    minute: 0,
                    hour: 0,
                    day: 1,
                    month: 1,
                    year: 2026,
                },
            };
            assert_eq!(message(&update)?["payload"]["kind"], name);
        }
        Ok(())
    }

    #[test]
    fn protections_are_shown_with_the_level_of_their_severity() {
        assert_eq!(protection_level(Severity::Fault), MessageLevel::Fault);
        assert_eq!(protection_level(Severity::Warning), MessageLevel::Warning);
    }

    #[test]
    fn board_messages_carry_where_the_board_produced_them() -> Result<(), serde_json::Error> {
        let update = MessageUpdate {
            kind: MessageLevel::Warning,
            payload: MessagePayload::Text("something went wrong".into()),
            board: "VCU".into(),
            origin: "main.c".into(),
            name: "warning".into(),
            timestamp: TIME,
        };
        let message = message(&update)?;
        assert_eq!(message["payload"]["origin"], "main.c");
        assert_eq!(message["payload"]["payload"], "something went wrong");
        Ok(())
    }

    #[test]
    fn a_backend_message_without_a_board_has_a_null_board() -> Result<(), serde_json::Error> {
        let message = message(&BackendMessage {
            kind: MessageLevel::Panic,
            board: None,
            text: "the pipeline stopped".into(),
            timestamp: TIME,
        })?;
        assert_eq!(message["payload"]["board"], serde_json::Value::Null);
        assert_eq!(message["payload"]["kind"], "panic");
        Ok(())
    }

    #[test]
    fn backend_message_kind_is_the_adj_name_of_the_level() -> Result<(), serde_json::Error> {
        for level in MessageLevel::ALL {
            let update = BackendMessage {
                kind: level,
                board: None,
                text: "text".into(),
                timestamp: TIME,
            };
            assert_eq!(message(&update)?["payload"]["kind"], level.name());
        }
        Ok(())
    }
}
