use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use software_core::model::{
    AdjId, Board, BoardId, DataPacket, MacAddress, Measurement, MeasurementKind, MessageLevel,
    MessagePacket, NumericKind, OrderPacket, Packet, PacketDef, PacketType, PodData,
    ProtectionPacket, ShortTimestamp, Value
};
use software_core::net::{Event, Notification};
use software_core::protocol::Index;
use tokio::sync::mpsc;
use tokio::time::{advance, timeout};

use super::{Config, FrontendEvent, spawn, timestamp};
use crate::event::{Problem, ProblemKind, ToPipeline};
use crate::payload::{
    MeasurementUpdate, MessagePayload, MessageTimestamp, ProtectionUpdate,
};
use crate::websocket::broker::Broker;

/// Builds a minimal ADJ fixture with one board (`PCU`, ID 5) containing a
/// 3-measurement `Data` packet (ID 551), an `Order` packet (ID 1001), and a
/// `Warning` message definition (ID 10).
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

/// Verifies that every non-telemetry `ToPipeline` variant is transformed and
/// forwarded to its corresponding broker topic immediately.
#[tokio::test]
async fn forwards_connections_protections_messages_problems_and_orders_immediately()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let sub = client.subscriber();
    let mut conn_sub = sub.subscribe_connections();
    let mut msg_sub = sub.subscribe_messages()?;
    let mut prot_sub = sub.subscribe_protections()?;
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let (_fe_tx, fe_rx) = mpsc::channel(16);
    let (problems_tx, _problems_rx) = mpsc::channel(16);
    let pipe_task = spawn(
        Config::default(),
        rx,
        fe_rx,
        problems_tx,
        client,
        pod_data,
        index,
    );

    // 1. Connection update
    tx.send(ToPipeline::Received(Arc::new(Notification {
        board: BoardId(5),
        at: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        event: Event::Connected,
    })))
    .await?;
    timeout(Duration::from_secs(1), conn_sub.changed()).await??;
    assert!(conn_sub.borrow_and_update().0["PCU"].is_connected);

    // 2. Protection event
    // Compound ADJv3 protection ID: high 3 bits = protection slot (1), low 13 bits = measurement ID (3001).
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
    let protection_update = ProtectionUpdate {
        id: AdjId((1 << 13) | 3001),
        timestamp: MessageTimestamp {
            second: 56,
            minute: 34,
            hour: 12,
            day: 14,
            month: 11,
            year: 2023,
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
    assert_eq!(got_prot, protection_update);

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
    assert_eq!(got_msg.kind, MessageLevel::Warning);
    assert_eq!(got_msg.board, "PCU");
    assert_eq!(got_msg.name, "pcu.c");
    assert_eq!(
        got_msg.payload,
        MessagePayload::Text("temp high".to_string())
    );
    assert_eq!(got_msg.timestamp.hour, 1);

    // 4. Problem (Fatal -> Fault)
    tx.send(ToPipeline::Problem(Problem {
        at: UNIX_EPOCH + Duration::from_secs(1_700_000_003),
        board: Some(BoardId(5)),
        kind: ProblemKind::Fatal,
        text: "decode failed".to_string(),
    }))
    .await?;
    let got_problem = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
    assert_eq!(got_problem.kind, MessageLevel::Fault);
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
    assert_eq!(got_sent.kind, MessageLevel::Info);
    assert_eq!(got_sent.name, "1001");
    assert_eq!(got_sent.board, "PCU");

    tx.send(ToPipeline::OrderFailed {
        at: UNIX_EPOCH + Duration::from_secs(1_700_000_005),
        order: OrderPacket::new(AdjId(1001), vec![]),
        reason: "board disconnected".to_string(),
    })
    .await?;
    let got_failed = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
    assert_eq!(got_failed.kind, MessageLevel::Warning);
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

/// Verifies 100 ms telemetry windowing (cumulative count, mean cycle time,
/// per-measurement last and average) and final flush when the input channel closes.
///
/// `start_paused = true` freezes Tokio's virtual clock so 100 ms intervals run
/// deterministically and instantaneously via `tokio::time::advance`.
#[tokio::test(start_paused = true)]
async fn batches_data_every_100ms_with_window_average_last_and_cycle_time()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let mut data_sub = client.subscriber().subscribe_data();
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let (_fe_tx, fe_rx) = mpsc::channel(16);
    let (problems_tx, _problems_rx) = mpsc::channel(16);
    let pipe_task = spawn(
        Config::default(),
        rx,
        fe_rx,
        problems_tx,
        client,
        pod_data,
        index,
    );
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

    // Advance once to trigger pipeline's 100 ms flush into the broker, yield
    // twice so both tasks process the queued update, then advance again to
    // trigger the broker's own 100 ms batch flush to `watch` subscribers.
    advance(Duration::from_millis(100)).await;
    tokio::task::yield_now().await;
    tokio::task::yield_now().await;
    advance(Duration::from_millis(100)).await;
    timeout(Duration::from_millis(10), data_sub.changed()).await??;

    let first = data_sub.borrow_and_update().0[&AdjId(551)].clone();
    assert_eq!(first.count, 3);
    // Deltas were 20 ms and 30 ms -> average 25 ms = 25_000_000 ns.
    assert_eq!(first.cycle_time, 25_000_000);
    assert_eq!(
        first.measurement_updates[&AdjId(3001)],
        MeasurementUpdate::Numeric {
            last: 30.0,
            average: 20.0,
        }
    );
    assert_eq!(
        first.measurement_updates[&AdjId(3002)],
        MeasurementUpdate::Boolean(true)
    );
    assert_eq!(
        first.measurement_updates[&AdjId(3003)],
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

    let second = data_sub.borrow_and_update().0[&AdjId(551)].clone();
    assert_eq!(second.count, 4);
    assert_eq!(second.cycle_time, 100_000_000);
    assert_eq!(
        second.measurement_updates[&AdjId(3001)],
        MeasurementUpdate::Numeric {
            last: 50.0,
            average: 50.0,
        }
    );
    Ok(())
}

/// Verifies that reconnecting within the 3 s grace window cancels the fatal
/// disconnect, while staying disconnected past 3 s reports `ProblemKind::Fatal`.
#[tokio::test(start_paused = true)]
async fn frontend_disconnect_allows_reconnect_and_reports_fatal_after_grace_period()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(16);
    let (fe_tx, fe_rx) = mpsc::channel(16);
    let (problems_tx, mut problems_rx) = mpsc::channel(16);
    let pipe_task = spawn(
        Config::default(),
        rx,
        fe_rx,
        problems_tx,
        client,
        pod_data,
        index,
    );
    tokio::task::yield_now().await;

    // Session 1 connects, disconnects, then session 2 connects after 2 s (within 3 s grace).
    fe_tx.send(FrontendEvent::Connected(1)).await?;
    fe_tx.send(FrontendEvent::Disconnected(1)).await?;
    tokio::task::yield_now().await;
    advance(Duration::from_secs(2)).await;
    fe_tx.send(FrontendEvent::Connected(2)).await?;
    tokio::task::yield_now().await;

    // Advance 2 s (past session 1's old 3 s grace deadline, before session 2's heartbeat expiry).
    advance(Duration::from_secs(2)).await;
    assert!(
        problems_rx.try_recv().is_err(),
        "reconnecting within the grace period must cancel the fatal problem"
    );

    // Session 2 disconnects and does not return within 3 s.
    fe_tx.send(FrontendEvent::Disconnected(2)).await?;
    tokio::task::yield_now().await;
    advance(Duration::from_millis(2_999)).await;
    assert!(problems_rx.try_recv().is_err());

    advance(Duration::from_millis(1)).await;
    let problem = timeout(Duration::from_millis(10), problems_rx.recv())
        .await?
        .ok_or("expected fatal problem on reconnect timeout")?;
    assert_eq!(problem.kind, ProblemKind::Fatal);
    assert_eq!(problem.board, None);

    drop(tx);
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;
    Ok(())
}

/// Verifies that `connection/heartbeat` keep-alives renew a session's 3 s
/// deadline, stale sessions expire independently, and losing the last live
/// session to a heartbeat timeout reports `ProblemKind::Fatal` immediately.
#[tokio::test(start_paused = true)]
async fn frontend_heartbeat_renews_liveness_and_expires_last_session_as_fatal()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(16);
    let (fe_tx, fe_rx) = mpsc::channel(16);
    let (problems_tx, mut problems_rx) = mpsc::channel(16);
    let pipe_task = spawn(
        Config::default(),
        rx,
        fe_rx,
        problems_tx,
        client,
        pod_data,
        index,
    );
    tokio::task::yield_now().await;

    // Two sessions connect at t = 0 (both expire at t = 3 s).
    fe_tx.send(FrontendEvent::Connected(1)).await?;
    fe_tx.send(FrontendEvent::Connected(2)).await?;
    tokio::task::yield_now().await;

    // At t = 2 s, session 1 sends a keep-alive (now expires at t = 5 s); session 2 goes silent.
    advance(Duration::from_secs(2)).await;
    fe_tx.send(FrontendEvent::Heartbeat(1)).await?;
    tokio::task::yield_now().await;

    // At t = 3 s, session 2 times out, but session 1 is still alive -> not fatal.
    advance(Duration::from_secs(1)).await;
    tokio::task::yield_now().await;
    assert!(problems_rx.try_recv().is_err());

    // At t = 4.999 s, session 1 is still within its keep-alive window.
    advance(Duration::from_millis(1_999)).await;
    assert!(problems_rx.try_recv().is_err());

    // At t = 5.000 s, session 1 expires -> last live frontend lost, fatal immediately.
    advance(Duration::from_millis(1)).await;
    let problem = timeout(Duration::from_millis(10), problems_rx.recv())
        .await?
        .ok_or("expected fatal problem when last frontend heartbeat expires")?;
    assert_eq!(problem.kind, ProblemKind::Fatal);
    assert_eq!(problem.board, None);

    drop(tx);
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;
    Ok(())
}

/// Verifies `timestamp::from_system_time` on boundary dates (Unix epoch and
/// a Gregorian leap day with millisecond counter).
#[test]
fn utc_calendar_conversion_handles_epoch_and_leap_day() {
    let epoch = timestamp::from_system_time(UNIX_EPOCH);
    assert_eq!(
        epoch,
        MessageTimestamp {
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
            second: 9,
            minute: 45,
            hour: 13,
            day: 29,
            month: 2,
            year: 2024,
        }
    );
}

/// Verifies that `pipeline` sheds UDP `Packet::Data` updates when `channels.pipeline`
/// saturates (while still forwarding discrete events like `OrderSent`), and resumes
/// processing `Packet::Data` once the backlog drops below the low-water mark.
#[tokio::test(start_paused = true)]
async fn pauses_udp_data_when_saturated_and_resumes_when_unsaturated()
    -> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let sub = client.subscriber();
    let mut data_sub = sub.subscribe_data();
    let mut msg_sub = sub.subscribe_messages()?;
    let broker_task = tokio::spawn(broker.run());

    // Capacity 16 -> default high_water = 13 (80%), low_water = 4 (25%).
    let (tx, rx) = mpsc::channel(16);
    let (_fe_tx, fe_rx) = mpsc::channel(16);
    let (problems_tx, _problems_rx) = mpsc::channel(16);
    let pipe_task = spawn(
        Config::default(),
        rx,
        fe_rx,
        problems_tx,
        client,
        pod_data,
        index,
    );

    let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let send_data = |step: u32| ToPipeline::Received(Arc::new(Notification {
        board: BoardId(5),
        at: t0 + Duration::from_millis(u64::from(step) * 5),
        event: Event::Received(Packet::Data(DataPacket::new(
            AdjId(551),
            vec![
                Value::Number(f64::from(step)),
                Value::Bool(true),
                Value::Enum("Idle".to_string()),
            ],
        ))),
    }));

    // Enqueue 14 items before `pipe_task` runs (>= high_water 13):
    // 7 Data frames -> 1 OrderSent -> 6 Data frames.
    for step in 1..=7 {
        tx.send(send_data(step)).await?;
    }
    tx.send(ToPipeline::OrderSent {
        at: t0 + Duration::from_millis(40),
        board: Some(BoardId(5)),
        order: OrderPacket::new(AdjId(1001), vec![]),
    })
        .await?;
    for step in 8..=13 {
        tx.send(send_data(step)).await?;
    }

    // OrderSent must still be forwarded immediately while saturated.
    let got_sent = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
    assert_eq!(got_sent.name, "1001");

    // Flush the 100 ms window: frames 1..=8 were dropped while saturated,
    // and frames 9..=13 were processed after the queue drained to <= 4.
    advance(Duration::from_millis(100)).await;
    timeout(Duration::from_millis(10), data_sub.changed()).await??;
    let first = data_sub.borrow_and_update().0[&AdjId(551)].clone();
    assert_eq!(first.count, 5);
    assert_eq!(
        first.measurement_updates[&AdjId(3001)],
        MeasurementUpdate::Numeric {
            last: 13.0,
            average: 11.0,
        }
    );

    // Queue is now empty (unsaturated): next UDP Data frame is processed normally.
    tx.send(send_data(99)).await?;
    tokio::task::yield_now().await;
    advance(Duration::from_millis(100)).await;
    timeout(Duration::from_millis(10), data_sub.changed()).await??;
    let second = data_sub.borrow_and_update().0[&AdjId(551)].clone();
    assert_eq!(second.count, 6);
    assert_eq!(
        second.measurement_updates[&AdjId(3001)],
        MeasurementUpdate::Numeric {
            last: 99.0,
            average: 99.0,
        }
    );

    drop(tx);
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;
    Ok(())
}
