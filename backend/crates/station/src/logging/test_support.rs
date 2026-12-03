//! Native ADJ and event fixtures shared by the logging tests.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, SystemTime},
};

use serde_json::json;
use software_core::{
    adj::Adj,
    model::{
        AdjId, Board, BoardId, DataPacket, MacAddress, Measurement, MeasurementKind, MessageLevel,
        NumericKind, Packet, PacketDef, PacketType, PodData, Protection, ProtectionKind,
        ProtectionPacket, Severity, ShortTimestamp, Value,
    },
    net::{Event, Notification},
    protocol::Index,
};

use super::{MeasurementKey, SessionSelection, ToLogging};

pub(super) type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;
pub(super) const LCU: BoardId = BoardId(1);
pub(super) const PCU: BoardId = BoardId(2);
pub(super) const TELEMETRY: AdjId = AdjId(1000);
pub(super) const SPEED: AdjId = AdjId(3000);
pub(super) const UNSELECTED: AdjId = AdjId(3001);
pub(super) const TEMPERATURE: AdjId = AdjId(3002);
pub(super) const ABOVE: AdjId = AdjId((1 << 13) | TEMPERATURE.0);
pub(super) const RANGE: AdjId = AdjId((2 << 13) | TEMPERATURE.0);
pub(super) const FAULT_MESSAGE: AdjId = AdjId(2);
pub(super) const WAIT: Duration = Duration::from_secs(3);

pub(super) fn definitions() -> (Arc<Adj>, Arc<Index>) {
    let measurement = |id, alias: &str| Measurement {
        id,
        alias: alias.into(),
        name: alias.into(),
        display_units: String::new(),
        kind: MeasurementKind::Numeric {
            wire_type: NumericKind::F64,
        },
        protections: vec![],
    };
    let mut temperature = measurement(TEMPERATURE, "temperature");
    temperature.protections = vec![
        Protection {
            id: AdjId(1),
            kind: ProtectionKind::Above { limit: 50.0 },
            severity: Severity::Fault,
            time: Duration::from_millis(500),
        },
        Protection {
            id: AdjId(2),
            kind: ProtectionKind::Range {
                min: 0.0,
                max: 100.0,
            },
            severity: Severity::Warning,
            time: Duration::ZERO,
        },
    ];
    let telemetry = PacketDef {
        id: TELEMETRY,
        board: LCU,
        name: "telemetry".into(),
        packet_type: PacketType::Data(vec![
            measurement(SPEED, "speed"),
            measurement(UNSELECTED, "unselected"),
        ]),
    };
    let protection = |board, id| PacketDef {
        id,
        board,
        name: "temperature protection".into(),
        packet_type: PacketType::Protection(temperature.clone()),
    };
    let board = |id, name: &str, packets: Vec<PacketDef>| Board {
        id,
        name: name.into(),
        ip: std::net::IpAddr::from([127, 0, 0, id.0 as u8]),
        mac: MacAddress([0; 6]),
        packets: packets
            .into_iter()
            .map(|packet| (packet.id, packet))
            .collect(),
    };
    // PCU has its own compound ID, so Index ownership checks remain meaningful.
    let pcu_protection = PacketDef {
        id: AdjId((1 << 13) | 3003),
        board: PCU,
        name: "PCU protection".into(),
        packet_type: PacketType::Protection(Measurement {
            id: AdjId(3003),
            ..temperature.clone()
        }),
    };
    let command = |id, alias, kind| Measurement {
        kind,
        ..measurement(AdjId(id), alias)
    };
    let enabled = command(4000, "enabled_command", MeasurementKind::Boolean);
    let speed = command(
        4001,
        "speed_command",
        MeasurementKind::Numeric {
            wire_type: NumericKind::F64,
        },
    );
    let mode = command(
        4002,
        "mode_command",
        MeasurementKind::Enum {
            options: vec!["Idle".into(), "run, \"fast\"\nnext".into()],
        },
    );
    let order = |id, name: &str, fields| PacketDef {
        id: AdjId(id),
        board: LCU,
        name: name.into(),
        packet_type: PacketType::Order(fields),
    };
    let boards = [
        board(
            LCU,
            "LCU",
            vec![
                telemetry,
                protection(LCU, ABOVE),
                protection(LCU, RANGE),
                order(2000, "Enable", vec![enabled.clone()]),
                order(2001, "Brake", vec![]),
                order(2002, "Set speed", vec![speed.clone()]),
                order(2003, "Configure, \"drive\"", vec![speed, enabled, mode]),
            ],
        ),
        board(PCU, "PCU", vec![pcu_protection]),
    ];
    let mut adj = Adj {
        pod_data: PodData {
            boards: boards.into_iter().map(|board| (board.id, board)).collect(),
        },
        info: Default::default(),
    };
    adj.info.message_levels = HashMap::from([(FAULT_MESSAGE, MessageLevel::Fault)]);
    let index = Arc::new(Index::new(&adj.pod_data, Some(&adj.info.message_levels)));
    (Arc::new(adj), index)
}

pub(super) fn selection() -> SessionSelection {
    SessionSelection {
        measurements: vec![MeasurementKey {
            board: LCU,
            measurement_id: SPEED,
        }],
        connected_boards: vec![LCU],
        selected_variables: json!({"LCU": ["speed"]}),
    }
}

pub(super) fn received(board: BoardId, at: SystemTime, event: Event) -> ToLogging {
    ToLogging::Received(Arc::new(Notification { board, at, event }))
}

pub(super) fn data(at: SystemTime, value: f64) -> ToLogging {
    received(
        LCU,
        at,
        Event::Received(Packet::Data(DataPacket::new(
            TELEMETRY,
            vec![Value::Number(value), Value::Number(999.0)],
        ))),
    )
}

pub(super) fn short_timestamp() -> ShortTimestamp {
    ShortTimestamp {
        hour: 12,
        minute: 30,
        second: 0,
        subsecond: 0,
    }
}

pub(super) fn protection(board: BoardId, id: AdjId, value: f64) -> ToLogging {
    received(
        board,
        SystemTime::now(),
        Event::Received(Packet::Protection(ProtectionPacket {
            id,
            timestamp: short_timestamp(),
            value: Value::Number(value),
        })),
    )
}
