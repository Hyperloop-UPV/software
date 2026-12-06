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

use super::accumulator::DataAccumulator;
use super::{Config, spawn, timestamp};
use crate::event::{Notice, NoticeKind, ToPipeline};
use crate::payload::{ConnectionUpdate, MeasurementUpdate, MessageTimestamp, ProtectionUpdate};
use crate::websocket::broker::Broker;

/// Builds a minimal ADJ fixture with two boards:
///
/// - `PCU` (ID 5): a 3-measurement `Data` packet (ID 551), an `Order` packet
///   (ID 1001) and a `Warning` message definition (ID 10);
/// - `BCU` (ID 6): a 1-measurement `Data` packet (ID 661).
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

    let current = Measurement {
        id: AdjId(3101),
        alias: "current".to_string(),
        name: "Current".to_string(),
        display_units: "A".to_string(),
        kind: MeasurementKind::Numeric {
            wire_type: NumericKind::F32,
        },
        protections: vec![],
    };
    let current_def = PacketDef {
        id: AdjId(661),
        board: BoardId(6),
        name: "Current".to_string(),
        packet_type: PacketType::Data(vec![current]),
    };
    let bcu = Board {
        id: BoardId(6),
        name: "BCU".to_string(),
        ip: IpAddr::from([192, 168, 0, 6]),
        mac: MacAddress([0; 6]),
        packets: HashMap::from([(current_def.id, current_def)]),
    };

    let pod_data = Arc::new(PodData {
        boards: HashMap::from([(pcu.id, pcu), (bcu.id, bcu)]),
    });
    let index = Arc::new(Index::new(&pod_data, None));
    (pod_data, index)
}

/// Verifies that every non-telemetry `ToPipeline` variant is transformed and
/// forwarded to its corresponding broker topic immediately.
#[tokio::test]
async fn forwards_connections_protections_and_board_messages_immediately()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let sub = client.subscriber();
    let mut conn_sub = sub.subscribe_connections();
    let mut msg_sub = sub.subscribe_messages()?;
    let mut prot_sub = sub.subscribe_protections()?;
    let mut backend_sub = sub.subscribe_backend_messages()?;
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let (data_tx, data_rx) = mpsc::channel(32);
    let pipe_task = spawn(Config::default(), rx, data_rx, client, pod_data, index);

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
    // As `payload/example/message.json`: `origin` is where on the board it was
    // produced, `name` the ADJ name of its level.
    let got_msg = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
    assert_eq!(got_msg.kind, MessageLevel::Warning);
    assert_eq!(got_msg.board, "PCU");
    assert_eq!(got_msg.origin, "pcu.c");
    assert_eq!(got_msg.name, "warning");
    assert_eq!(got_msg.payload, "temp high");
    assert_eq!(got_msg.timestamp.hour, 1);

    drop((tx, data_tx));
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;
    // Board messages never go on `backend/message`.
    assert!(backend_sub.try_recv().is_err());
    Ok(())
}

/// Verifies that notices and order outcomes are published as messages from
/// the backend itself (`backend/message`), never on `message/update`.
#[tokio::test]
async fn publishes_notices_and_order_outcomes_as_backend_messages()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let sub = client.subscriber();
    let mut msg_sub = sub.subscribe_messages()?;
    let mut backend_sub = sub.subscribe_backend_messages()?;
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let (data_tx, data_rx) = mpsc::channel(32);
    let pipe_task = spawn(Config::default(), rx, data_rx, client, pod_data, index);
    let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000);

    // 1. Notices keep their kind; a silent one is never published.
    for (kind, board, text) in [
        (NoticeKind::Silent, None, "only traced"),
        (NoticeKind::Info, None, "recording started"),
        (NoticeKind::Warning, Some(BoardId(5)), "PCU: write failed"),
        (NoticeKind::Fatal, Some(BoardId(5)), "PCU: decode failed"),
    ] {
        tx.send(ToPipeline::Notice(Notice {
            at,
            board,
            kind,
            text: text.to_string(),
        }))
        .await?;
    }
    for (level, board, text) in [
        (MessageLevel::Info, None, "recording started"),
        (MessageLevel::Warning, Some("PCU"), "PCU: write failed"),
        (MessageLevel::Fault, Some("PCU"), "PCU: decode failed"),
    ] {
        let got = timeout(Duration::from_secs(1), backend_sub.recv()).await??;
        assert_eq!(got.kind, level);
        assert_eq!(got.board.as_deref(), board);
        assert_eq!(got.text, text);
    }

    // 2. Order outcomes name the order as the ADJ does; the fault (id 0,
    //    not declared in this fixture) concerns no single board.
    tx.send(ToPipeline::OrderSent {
        at,
        board: Some(BoardId(5)),
        order: OrderPacket::new(AdjId(1001), vec![]),
    })
    .await?;
    tx.send(ToPipeline::OrderSent {
        at,
        board: None,
        order: OrderPacket::new(AdjId(0), vec![]),
    })
    .await?;
    tx.send(ToPipeline::OrderFailed {
        at,
        order: OrderPacket::new(AdjId(1001), vec![]),
        reason: "PCU is not connected".to_string(),
    })
    .await?;
    tx.send(ToPipeline::OrderFailed {
        at,
        order: OrderPacket::new(AdjId(0), vec![]),
        reason: "TCP not available".to_string(),
    })
    .await?;
    for (level, board, text) in [
        (MessageLevel::Info, Some("PCU"), "Order Start sent"),
        (MessageLevel::Info, None, "Order 0 sent to every board"),
        (
            MessageLevel::Warning,
            Some("PCU"),
            "Order Start not sent: PCU is not connected",
        ),
        (
            MessageLevel::Warning,
            None,
            "Order 0 not sent: TCP not available",
        ),
    ] {
        let got = timeout(Duration::from_secs(1), backend_sub.recv()).await??;
        assert_eq!(got.kind, level);
        assert_eq!(got.board.as_deref(), board);
        assert_eq!(got.text, text);
    }

    drop((tx, data_tx));
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;
    // Nothing the backend produces goes on `message/update`.
    assert!(msg_sub.try_recv().is_err());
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
    let (data_tx, data_rx) = mpsc::channel(32);
    let pipe_task = spawn(Config::default(), rx, data_rx, client, pod_data, index);
    tokio::task::yield_now().await;

    let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let samples = [
        (t0, 10.0, false, "Idle"),
        (t0 + Duration::from_millis(20), 20.0, true, "Idle"),
        (t0 + Duration::from_millis(50), 30.0, true, "Fault"),
    ];

    for (at, voltage, active, state) in samples {
        data_tx
            .send(Arc::new(Notification {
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
            }))
            .await?;
    }
    tokio::task::yield_now().await;

    // Advance once to trigger pipeline's 100 ms flush into the broker and
    // yield twice so both tasks process the queued update. The second advance
    // only fires an empty window, which publishes nothing.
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
    data_tx
        .send(data_notification(t0 + Duration::from_millis(150), 50.0))
        .await?;

    // Closing both queues flushes remaining data immediately and stops both tasks cleanly.
    drop((tx, data_tx));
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

/// Verifies `timestamp::from_system_time` on boundary dates (Unix epoch and
/// a Gregorian leap day, whose milliseconds are dropped).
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

/// Verifies that `pipeline` keeps reading telemetry (⑨) after ⑥ closes, and
/// only stops, with a final flush, once both queues are closed.
#[tokio::test]
async fn stops_only_once_both_queues_close_and_flushes_what_is_left()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let data_sub = client.subscriber().subscribe_data();
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let (data_tx, data_rx) = mpsc::channel(32);
    let pipe_task = spawn(Config::default(), rx, data_rx, client, pod_data, index);

    // ⑥ closes first: telemetry still has to get through.
    drop(tx);
    data_tx
        .send(data_notification(
            UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            7.0,
        ))
        .await?;
    tokio::task::yield_now().await;
    assert!(!pipe_task.is_finished(), "⑨ is still open");

    drop(data_tx);
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;

    let packet = data_sub.borrow().0[&AdjId(551)].clone();
    assert_eq!(packet.count, 1);
    assert_eq!(
        packet.measurement_updates[&AdjId(3001)],
        MeasurementUpdate::Numeric {
            last: 7.0,
            average: 7.0,
        }
    );
    Ok(())
}

/// Verifies that every flush publishes the whole `podData/update` map, since
/// the broker replaces it on every publication: a packet with no frames in a
/// window keeps its last values, and a window with no frames at all
/// publishes nothing.
///
/// With the clock paused, Tokio moves it to the next timer as soon as every
/// task is idle, so each flush follows on its own once the frames are read.
#[tokio::test(start_paused = true)]
async fn every_flush_publishes_every_packet_and_an_empty_window_nothing()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let mut data_sub = client.subscriber().subscribe_data();
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let (data_tx, data_rx) = mpsc::channel(32);
    let pipe_task = spawn(Config::default(), rx, data_rx, client, pod_data, index);
    let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);

    // 1st window: both packets.
    data_tx.send(data_notification(t0, 10.0)).await?;
    data_tx.send(bcu_notification(t0, 1.0)).await?;
    timeout(Duration::from_secs(1), data_sub.changed()).await??;
    let first = data_sub.borrow_and_update().clone();
    assert_eq!(first.0.len(), 2);
    assert_eq!(first.0[&AdjId(661)].count, 1);

    // 2nd window: only BCU's packet. PCU's stays in the map as it was.
    data_tx
        .send(bcu_notification(t0 + Duration::from_millis(100), 2.0))
        .await?;
    timeout(Duration::from_secs(1), data_sub.changed()).await??;
    let second = data_sub.borrow_and_update().clone();
    assert_eq!(second.0.len(), 2);
    assert_eq!(second.0[&AdjId(551)], first.0[&AdjId(551)]);
    assert_eq!(second.0[&AdjId(661)].count, 2);
    assert_eq!(second.0[&AdjId(661)].cycle_time, 100_000_000);
    assert_eq!(
        second.0[&AdjId(661)].measurement_updates[&AdjId(3101)],
        MeasurementUpdate::Numeric {
            last: 2.0,
            average: 2.0,
        }
    );

    // No frames: three more ticks go by without a publication.
    assert!(
        timeout(Duration::from_millis(350), data_sub.changed())
            .await
            .is_err(),
        "an empty window published"
    );

    drop((tx, data_tx));
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;
    Ok(())
}

/// Verifies that every board the ADJ declares is published as disconnected
/// at startup, and that the map is published again only when a board's state
/// actually changes.
#[tokio::test]
async fn publishes_every_board_at_startup_and_connections_only_on_change()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let sub = client.subscriber();
    let mut conn_sub = sub.subscribe_connections();
    let mut prot_sub = sub.subscribe_protections()?;
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let (data_tx, data_rx) = mpsc::channel(32);
    let pipe_task = spawn(Config::default(), rx, data_rx, client, pod_data, index);

    // At startup: every board, all disconnected.
    timeout(Duration::from_secs(1), conn_sub.changed()).await??;
    let update = conn_sub.borrow_and_update().clone();
    assert_eq!(connected(&update), [("BCU", false), ("PCU", false)]);

    tx.send(connection(BoardId(5), Event::Connected)).await?;
    timeout(Duration::from_secs(1), conn_sub.changed()).await??;
    let update = conn_sub.borrow_and_update().clone();
    assert_eq!(connected(&update), [("BCU", false), ("PCU", true)]);

    // The same state again publishes nothing. The protection behind it goes
    // through the same queues, so once it arrives the repeated `Connected`
    // has been handled.
    tx.send(connection(BoardId(5), Event::Connected)).await?;
    tx.send(ToPipeline::Received(Arc::new(Notification {
        board: BoardId(5),
        at: UNIX_EPOCH,
        event: Event::Received(Packet::Protection(ProtectionPacket {
            id: AdjId((1 << 13) | 3001),
            timestamp: ShortTimestamp {
                hour: 0,
                minute: 0,
                second: 0,
                subsecond: 0,
            },
            value: Value::Number(48.5),
        })),
    })))
    .await?;
    timeout(Duration::from_secs(1), prot_sub.recv()).await??;
    assert!(!conn_sub.has_changed()?, "a repeated state was published");

    tx.send(connection(BoardId(5), Event::Disconnected)).await?;
    timeout(Duration::from_secs(1), conn_sub.changed()).await??;
    let update = conn_sub.borrow_and_update().clone();
    assert_eq!(connected(&update), [("BCU", false), ("PCU", false)]);

    drop((tx, data_tx));
    timeout(Duration::from_secs(1), pipe_task).await??;
    timeout(Duration::from_secs(1), broker_task).await??;
    Ok(())
}

/// Verifies that `pipeline` stops as soon as the broker is gone, without
/// waiting for `event` to close its queues, so that `event` sees ⑥ and ⑨
/// closed.
#[tokio::test]
async fn stops_when_the_broker_is_gone_and_closes_both_queues()
-> Result<(), Box<dyn std::error::Error>> {
    let (pod_data, index) = sample_fixture();
    let (broker, client) = Broker::new();
    let mut conn_sub = client.subscriber().subscribe_connections();
    let broker_task = tokio::spawn(broker.run());

    let (tx, rx) = mpsc::channel(32);
    let (data_tx, data_rx) = mpsc::channel(32);
    let pipe_task = spawn(Config::default(), rx, data_rx, client, pod_data, index);
    timeout(Duration::from_secs(1), conn_sub.changed()).await??;

    // The broker goes away while pipeline is running.
    broker_task.abort();
    assert!(broker_task.await.is_err_and(|err| err.is_cancelled()));

    // The next publication fails: pipeline stops with ⑥ and ⑨ still open.
    tx.send(connection(BoardId(5), Event::Connected)).await?;
    timeout(Duration::from_secs(1), pipe_task).await??;
    assert!(tx.is_closed());
    assert!(data_tx.is_closed());
    Ok(())
}

/// Verifies that the accumulator ignores a packet the ADJ does not declare as
/// `Data` (an unknown id, or an order's id) instead of failing.
#[test]
fn accumulator_ignores_packets_the_adj_does_not_declare_as_data() {
    let (_, index) = sample_fixture();
    let mut accumulator = DataAccumulator::default();
    for id in [AdjId(9999), AdjId(1001)] {
        accumulator.record(
            &DataPacket::new(id, vec![Value::Number(1.0)]),
            UNIX_EPOCH,
            &index,
        );
    }
    assert!(accumulator.drain_updates(&index).is_empty());
}

/// Verifies that a reception earlier than the previous one (the system clock
/// stepped back) adds no interval to `cycleTime`, and that the next interval
/// is measured from it.
#[test]
fn accumulator_skips_the_interval_when_the_clock_goes_back() {
    let (_, index) = sample_fixture();
    let mut accumulator = DataAccumulator::default();
    let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for at in [
        t0,
        t0 - Duration::from_millis(10),
        t0 + Duration::from_millis(20),
    ] {
        accumulator.record(&bcu_packet(1.0), at, &index);
    }

    let updates = accumulator.drain_updates(&index);
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].count, 3);
    // Only the last interval counts: from -10 ms to +20 ms.
    assert_eq!(updates[0].cycle_time, 30_000_000);
}

/// Verifies that a packet with fewer values than the ADJ declares is still
/// counted and its values recorded, and that a measurement whose value comes
/// in another kind takes the new kind.
#[test]
fn accumulator_records_what_it_can_from_a_malformed_packet() {
    let (_, index) = sample_fixture();
    let mut accumulator = DataAccumulator::default();
    let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    accumulator.record(
        &DataPacket::new(
            AdjId(551),
            vec![
                Value::Number(10.0),
                Value::Bool(true),
                Value::Enum("Idle".to_string()),
            ],
        ),
        t0,
        &index,
    );
    // 551 declares three measurements: this one brings two, the second one
    // a number instead of a boolean.
    accumulator.record(
        &DataPacket::new(AdjId(551), vec![Value::Number(20.0), Value::Number(1.0)]),
        t0 + Duration::from_millis(10),
        &index,
    );

    let updates = accumulator.drain_updates(&index);
    assert_eq!(updates.len(), 1);
    let update = &updates[0].measurement_updates;
    assert_eq!(updates[0].count, 2);
    assert_eq!(
        update[&AdjId(3001)],
        MeasurementUpdate::Numeric {
            last: 20.0,
            average: 15.0,
        }
    );
    assert_eq!(
        update[&AdjId(3002)],
        MeasurementUpdate::Numeric {
            last: 1.0,
            average: 1.0,
        }
    );
    assert_eq!(
        update[&AdjId(3003)],
        MeasurementUpdate::Enum("Idle".to_string())
    );
}

/// A telemetry notification for packet 551 of the fixture, as `event` sends
/// it on ⑨.
fn data_notification(at: std::time::SystemTime, voltage: f64) -> Arc<Notification> {
    Arc::new(Notification {
        board: BoardId(5),
        at,
        event: Event::Received(Packet::Data(DataPacket::new(
            AdjId(551),
            vec![
                Value::Number(voltage),
                Value::Bool(true),
                Value::Enum("Idle".to_string()),
            ],
        ))),
    })
}

/// Packet 661 of the fixture (BCU's only measurement).
fn bcu_packet(current: f64) -> DataPacket {
    DataPacket::new(AdjId(661), vec![Value::Number(current)])
}

/// A telemetry notification for packet 661 of the fixture, as `event` sends
/// it on ⑨.
fn bcu_notification(at: std::time::SystemTime, current: f64) -> Arc<Notification> {
    Arc::new(Notification {
        board: BoardId(6),
        at,
        event: Event::Received(Packet::Data(bcu_packet(current))),
    })
}

/// A board connecting or disconnecting, as `event` sends it on ⑥.
fn connection(board: BoardId, event: Event) -> ToPipeline {
    ToPipeline::Received(Arc::new(Notification {
        board,
        at: UNIX_EPOCH,
        event,
    }))
}

/// The connection map as `(board, connected)` pairs, sorted by board name.
fn connected(update: &ConnectionUpdate) -> Vec<(&str, bool)> {
    let mut boards: Vec<(&str, bool)> = update
        .0
        .values()
        .map(|board| (board.name.as_str(), board.is_connected))
        .collect();
    boards.sort_unstable();
    boards
}
