use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use software_core::model::{
    AdjId, Board, BoardId, DataPacket, MacAddress, Measurement, MeasurementKind, MessageLevel,
    MessagePacket, NumericKind, OrderPacket, Packet, PacketDef, PacketType, PodData,
    ProtectionPacket, ShortTimestamp, Value,
};
use software_core::net::{Event, Notification};
use software_core::protocol::Index;
use tokio::sync::mpsc;
use tokio::time::{advance, timeout};

use super::{Config, spawn, timestamp};
use crate::event::{Problem, ProblemKind, ToPipeline};
use crate::payload::{
    MeasurementUpdate, MessageKind, MessagePayload, MessageTimestamp, ProtectionUpdate,
};
use crate::websocket::broker::Broker;

fn sample_fixture() -> (Arc<PodData>, Arc<Index>) {
    let voltage_a = Measurement {
        id: AdjId(3001),
        alias: "voltage_battery_a".to_string(),
        name: "Voltage Battery A".to_string(),
        display_units: "V".to_string(),
        kind: MeasurementKind::Numeric {
            wire_type: NumericKind::F32,
        },
        protections: vec![],
    };
    let active = Measurement {
        id: AdjId(3002),
        alias: "is_active".to_string(),
        name: "Is Active".to_string(),
        display_units: String::new(),
        kind: MeasurementKind::Boolean,
        protections: vec![],
    };
    let state = Measurement {
        id: AdjId(3003),
        alias: "state".to_string(),
        name: "State".to_string(),
        display_units: String::new(),
        kind: MeasurementKind::Enum {
            options: vec!["Idle".to_string(), "Fault".to_string()],
        },
        protections: vec![],
    };

    let data_def = PacketDef {
        id: AdjId(551),
        board: BoardId(5),
        name: "Batteries Voltage".to_string(),
        packet_type: PacketType::Data(vec![voltage_a, active, state]),
    };
    let order_def = PacketDef {
        id: AdjId(1001),
        board: BoardId(5),
        name: "Start".to_string(),
        packet_type: PacketType::Order(vec![]),
    };
    let msg_def = PacketDef {
        id: AdjId(10),
        board: BoardId(0),
        name: "warning".to_string(),
        packet_type: PacketType::Message(MessageLevel::Warning),
    };

    let pcu = Board {
        id: BoardId(5),
        name: "PCU".to_string(),
        ip: IpAddr::from([192, 168, 0, 5]),
        mac: MacAddress([0; 6]),
        packets: HashMap::from([
            (data_def.id, data_def),
            (order_def.id, order_def),
            (msg_def.id, msg_def),
        ]),
    };

    let pod_data = Arc::new(PodData {
        boards: HashMap::from([(pcu.id, pcu)]),
    });
    let index = Arc::new(Index::new(&pod_data, None));
    (pod_data, index)
}

#[tokio::test]
async fn forwards_connections_protections_messages_problems_and_orders_immediately()
    -> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let mut conn_sub = client.subscribe_connections();
    let mut msg_sub = client.subscribe_messages()?;
    let mut prot_sub = client.subscribe_protections()?;
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let pipe_task = spawn(Config::default(), rx, client, pod_data, index);

    // 1. Connection update
    tx.send(ToPipeline::Received(Arc::new(Notification {
        board: BoardId(5),
        at: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        event: Event::Connected,
    })))
        .await?;
    timeout(Duration::from_secs(1), conn_sub.changed()).await??;
    assert!(conn_sub.borrow_and_update()["PCU"].is_connected);

    // 2. Protection event
    let protection = ProtectionPacket {
        id: AdjId((1 << 13) | 3001),
        timestamp: ShortTimestamp {
            hour: 12,
            minute: 34,
            second: 56,
            subsecond: 7,
        },
        value: Value::Number(48.5),
    };
    tx.send(ToPipeline::Received(Arc::new(Notification {
        board: BoardId(5),
        at: UNIX_EPOCH + Duration::from_secs(1_700_000_001),
        event: Event::Received(Packet::Protection(protection.clone())),
    })))
        .await?;
    let got_prot = timeout(Duration::from_secs(1), prot_sub.recv()).await??;
    assert_eq!(got_prot, ProtectionUpdate::from(protection));

    // 3. Board message
    tx.send(ToPipeline::Received(Arc::new(Notification {
        board: BoardId(5),
        at: UNIX_EPOCH + Duration::from_secs(1_700_000_002),
        event: Event::Received(Packet::Message(MessagePacket {
            id: AdjId(10),
            timestamp: ShortTimestamp {
                hour: 1,
                minute: 2,
                second: 3,
                subsecond: 4,
            },
            origin: "pcu.c".to_string(),
            message: "temp high".to_string(),
        })),
    })))
        .await?;
    let got_msg = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
    assert_eq!(got_msg.kind, MessageKind::Warning);
    assert_eq!(got_msg.board, "PCU");
    assert_eq!(got_msg.name, "pcu.c");
    assert_eq!(got_msg.payload, MessagePayload::Text("temp high".to_string()));
    assert_eq!(got_msg.timestamp.hour, 1);
    assert_eq!(got_msg.timestamp.counter, 4);

    // 4. Problem (Fatal -> Fault)
    tx.send(ToPipeline::Problem(Problem {
        at: UNIX_EPOCH + Duration::from_secs(1_700_000_003),
        board: Some(BoardId(5)),
        kind: ProblemKind::Fatal,
        text: "decode failed".to_string(),
    }))
        .await?;
    let got_problem = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
    assert_eq!(got_problem.kind, MessageKind::Fault);
    assert_eq!(got_problem.board, "PCU");
    assert_eq!(
        got_problem.payload,
        MessagePayload::Text("decode failed".to_string())
    );

    // 5. OrderSent & OrderFailed
    tx.send(ToPipeline::OrderSent {
        at: UNIX_EPOCH + Duration::from_secs(1_700_000_004),
        board: Some(BoardId(5)),
        order: OrderPacket::new(AdjId(1001), vec![]),
    })
        .await?;
    let got_sent = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
    assert_eq!(got_sent.kind, MessageKind::Info);
    assert_eq!(got_sent.name, "1001");
    assert_eq!(got_sent.board, "PCU");

    tx.send(ToPipeline::OrderFailed {
        at: UNIX_EPOCH + Duration::from_secs(1_700_000_005),
        order: OrderPacket::new(AdjId(1001), vec![]),
        reason: "board disconnected".to_string(),
    })
        .await?;
    let got_failed = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
    assert_eq!(got_failed.kind, MessageKind::Warning);
    assert_eq!(got_failed.name, "1001");
    assert_eq!(
        got_failed.payload,
        MessagePayload::Text("board disconnected".to_string())
    );

    drop(tx);
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn batches_data_every_100ms_with_window_average_last_and_cycle_time()
    -> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let mut data_sub = client.subscribe_data();
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let pipe_task = spawn(Config::default(), rx, client, pod_data, index);
    tokio::task::yield_now().await;

    let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let samples = [
        (t0, 10.0, false, "Idle"),
        (t0 + Duration::from_millis(20), 20.0, true, "Idle"),
        (t0 + Duration::from_millis(50), 30.0, true, "Fault"),
    ];

    for (at, voltage, active, state) in samples {
        tx.send(ToPipeline::Received(Arc::new(Notification {
            board: BoardId(5),
            at,
            event: Event::Received(Packet::Data(DataPacket::new(
                AdjId(551),
                vec![
                    Value::Number(voltage),
                    Value::Bool(active),
                    Value::Enum(state.to_string()),
                ],
            ))),
        })))
            .await?;
    }
    tokio::task::yield_now().await;

    // First 100 ms tick flushes pipeline -> broker; next 100 ms tick flushes broker -> watch.
    advance(Duration::from_millis(100)).await;
    tokio::task::yield_now().await;
    tokio::task::yield_now().await;
    advance(Duration::from_millis(100)).await;
    timeout(Duration::from_millis(10), data_sub.changed()).await??;

    let first = data_sub.borrow_and_update()[&551].clone();
    assert_eq!(first.count, 3);
    // Deltas were 20 ms and 30 ms -> average 25 ms = 25_000_000 ns.
    assert_eq!(first.cycle_time, 25_000_000);
    assert_eq!(
        first.measurement_updates["voltage_battery_a"],
        MeasurementUpdate::Numeric {
            last: 30.0,
            average: 20.0,
        }
    );
    assert_eq!(
        first.measurement_updates["is_active"],
        MeasurementUpdate::Boolean(true)
    );
    assert_eq!(
        first.measurement_updates["state"],
        MeasurementUpdate::Enum("Fault".to_string())
    );

    // Next window resets the measurement average while preserving cumulative count.
    tx.send(ToPipeline::Received(Arc::new(Notification {
        board: BoardId(5),
        at: t0 + Duration::from_millis(150),
        event: Event::Received(Packet::Data(DataPacket::new(
            AdjId(551),
            vec![
                Value::Number(50.0),
                Value::Bool(false),
                Value::Enum("Idle".to_string()),
            ],
        ))),
    })))
        .await?;

    // Dropping `tx` flushes remaining data immediately and stops both tasks cleanly.
    drop(tx);
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;

    let second = data_sub.borrow_and_update()[&551].clone();
    assert_eq!(second.count, 4);
    assert_eq!(second.cycle_time, 100_000_000);
    assert_eq!(
        second.measurement_updates["voltage_battery_a"],
        MeasurementUpdate::Numeric {
            last: 50.0,
            average: 50.0,
        }
    );
    Ok(())
}

#[test]
fn utc_calendar_conversion_handles_epoch_and_leap_day() {
    let epoch = timestamp::from_system_time(UNIX_EPOCH);
    assert_eq!(
        epoch,
        MessageTimestamp {
            counter: 0,
            second: 0,
            minute: 0,
            hour: 0,
            day: 1,
            month: 1,
            year: 1970,
        }
    );

    // 2024-02-29 13:45:09.250 UTC = 1_709_214_309 s + 250 ms
    let leap = timestamp::from_system_time(
        UNIX_EPOCH + Duration::from_secs(1_709_214_309) + Duration::from_millis(250),
    );
    assert_eq!(
        leap,
        MessageTimestamp {
            counter: 250,
            second: 9,
            minute: 45,
            hour: 13,
            day: 29,
            month: 2,
            year: 2024,
        }
    );
}