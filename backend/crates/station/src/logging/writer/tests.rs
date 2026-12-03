use std::{
    fs,
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use software_core::{
    logger::CsvFile,
    model::{AdjId, MessagePacket, OrderPacket, Protection, ProtectionPacket, Value},
    net::Event,
};
use tokio::sync::oneshot;
use tokio::time::timeout;

use super::*;
use crate::logging::{Config, test_support::*};

fn time(wall_time: &str) -> Result<RecordTime, jiff::Error> {
    Ok(RecordTime {
        instant: u128::MAX,
        wall_time: wall_time.parse()?,
    })
}

#[test]
fn native_csv_formats_preserve_fields_without_headers() -> TestResult {
    let temp = tempfile::tempdir()?;
    let (adj, index) = definitions();
    let catalog = Catalog::new(adj, index);
    let mut files = SessionFiles::open(temp.path(), &selection(), &catalog)?;
    let mut stamp = time("2026-07-15T13:30:05Z")?;
    stamp.instant = 35000;
    files.write(stamp, &data(SystemTime::now(), 12.5), u64::MAX, &catalog)?;
    files.write(stamp, &protection(LCU, ABOVE, 55.0), u64::MAX, &catalog)?;
    files.write(stamp, &protection(LCU, RANGE, 105.0), u64::MAX, &catalog)?;
    files.write(
        stamp,
        &received(
            LCU,
            SystemTime::now(),
            Event::Received(Packet::Message(MessagePacket {
                id: FAULT_MESSAGE,
                timestamp: short_timestamp(),
                origin: "control.cpp:123".into(),
                message: "failed, \"overload\"\nagain".into(),
            })),
        ),
        u64::MAX,
        &catalog,
    )?;
    assert!(files.close().is_empty());
    assert_eq!(
        fs::read_to_string(temp.path().join("data/LCU/speed.csv"))?,
        "35000,LCU,backend,12.5\n"
    );
    assert!(!temp.path().join("data/LCU/unselected.csv").exists());
    // These notifications contain no confirmed outgoing order.
    assert!(fs::read(temp.path().join("order/order.csv"))?.is_empty());
    assert_eq!(
        fs::read_to_string(temp.path().join("protections/LCU.csv"))?,
        format!(
            "35000,LCU,backend,{},fault,above,50,,3002,55,500ms\n35000,LCU,backend,{},warning,range,0,100,3002,105,0\n",
            ABOVE.0, RANGE.0
        )
    );
    assert_eq!(
        fs::read_to_string(temp.path().join("messages/messages.csv"))?,
        "35000,LCU,backend,LCU,control.cpp:123,fault,\"failed, \"\"overload\"\"\nagain\"\n"
    );
    Ok(())
}

#[test]
fn order_payload_offsets_and_large_instants_are_preserved() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut orders = OrderLogger::open(temp.path())?;
    let (_, index) = definitions();
    let mut summer = time("2026-07-15T13:30:05Z")?;
    summer.instant = 35000;
    let order = OrderPacket::new(
        AdjId(2003),
        vec![
            Value::Number(1.5),
            Value::Bool(true),
            Value::Enum("run, \"fast\"\nnext".into()),
        ],
    );
    orders.write(summer, &order, "LCU", index.packet(order.id), u64::MAX)?;
    orders.write(
        time("2026-11-27T14:30:05Z")?,
        &OrderPacket::new(AdjId(2001), vec![]),
        "LCU",
        index.packet(AdjId(2001)),
        u64::MAX,
    )?;
    orders.file.close()?;
    let payload = serde_json::json!({"id":2003,"name":"Configure, \"drive\"","parameters":[
        {"id":4001,"alias":"speed_command","type":"float64","value":1.5},
        {"id":4000,"alias":"enabled_command","type":"bool","value":true},
        {"id":4002,"alias":"mode_command","type":"enum","value":"run, \"fast\"\nnext"}
    ]});
    // Decode the JSON cell and verify CSV escaping of
    // commas, quotes and JSON-escaped newlines in both names and values.
    let contents = fs::read_to_string(temp.path().join("order/order.csv"))?;
    let lines: Vec<_> = contents.lines().collect();
    assert_eq!(lines.len(), 2);
    let read_payload =
        |line: &str| -> Result<serde_json::Value, Box<dyn std::error::Error + Send + Sync>> {
            let escaped = line
                .split_once(",\"")
                .ok_or("missing CSV payload")?
                .1
                .rsplit_once("\",")
                .ok_or("missing CSV timestamp")?
                .0;
            Ok(serde_json::from_str(&escaped.replace("\"\"", "\""))?)
        };
    assert_eq!(read_payload(lines[0])?, payload);
    assert!(lines[0].starts_with("35000,backend,LCU,2003,"));
    assert!(lines[0].ends_with(",2026-07-15T15-30-05+02:00"));
    assert_eq!(
        read_payload(lines[1])?,
        serde_json::json!({"id":2001,"name":"Brake","parameters":[]})
    );
    assert!(lines[1].starts_with(&format!("{},backend,LCU,2001,", u128::MAX)));
    assert!(lines[1].ends_with(",2026-11-27T15-30-05+01:00"));
    Ok(())
}

#[test]
fn confirmed_broadcast_orders_use_all_as_destination() -> TestResult {
    let temp = tempfile::tempdir()?;
    let (adj, index) = definitions();
    let catalog = Catalog::new(adj, index);
    let mut files = SessionFiles::open(temp.path(), &selection(), &catalog)?;
    let order = ToLogging::OrderSent {
        at: SystemTime::now(),
        board: None,
        order: OrderPacket::new(AdjId(0), vec![]),
    };
    assert!(catalog.validate(&order)?);
    files.write(time("2026-11-27T14:30:05Z")?, &order, u64::MAX, &catalog)?;
    assert!(files.close().is_empty());
    assert_eq!(
        fs::read_to_string(temp.path().join("order/order.csv"))?,
        format!(
            "{},backend,all,0,\"{{\"\"id\"\":0,\"\"name\"\":\"\"Fault\"\",\"\"parameters\"\":[]}}\",2026-11-27T15-30-05+01:00\n",
            u128::MAX
        )
    );
    Ok(())
}

#[test]
fn non_finite_order_values_are_rejected_before_starting_a_csv_row() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut orders = OrderLogger::open(temp.path())?;
    let (_, index) = definitions();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(
            orders.write(
                time("2026-11-27T14:30:05Z")?,
                &OrderPacket::new(AdjId(2002), vec![Value::Number(value)]),
                "LCU",
                index.packet(AdjId(2002)),
                u64::MAX
            ),
            Err(Error::OrderPayload(_))
        ));
    }
    orders.file.close()?;
    assert!(fs::read(temp.path().join("order/order.csv"))?.is_empty());
    Ok(())
}

#[test]
fn close_attempts_every_file_even_when_one_flush_fails() -> TestResult {
    struct Destination {
        flushed: Arc<AtomicBool>,
        fail: bool,
    }
    impl Write for Destination {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.flushed.store(true, Ordering::SeqCst);
            if self.fail {
                Err(io::Error::other("disk full"))
            } else {
                Ok(())
            }
        }
    }
    let first = Arc::new(AtomicBool::new(false));
    let second = Arc::new(AtomicBool::new(false));
    let files = [
        CsvFile::new(
            Destination {
                flushed: first.clone(),
                fail: true,
            },
            "first",
            &[],
        )?,
        CsvFile::new(
            Destination {
                flushed: second.clone(),
                fail: false,
            },
            "second",
            &[],
        )?,
    ];
    assert_eq!(close_files(files.into_iter()).len(), 1);
    assert!(first.load(Ordering::SeqCst));
    assert!(second.load(Ordering::SeqCst));
    Ok(())
}

#[tokio::test]
async fn observed_full_input_stops_notifies_drains_and_keeps_the_receiver_alive() -> TestResult {
    let temp = tempfile::tempdir()?;
    let run = BackendRun::new(
        Config {
            logging_path: temp.path().into(),
            ..Config::default()
        },
        "adj",
    )?;
    let (adj, index) = definitions();
    let (sender, input) = mpsc::channel(2);
    let (controls, control_rx) = mpsc::unbounded_channel();
    let (updates, mut status) = watch::channel(Status::default());
    let mut writer = Writer {
        run,
        input,
        controls: control_rx,
        updates,
        status: Status::default(),
        catalog: Catalog::new(adj, index),
        options: WriterOptions::default(),
        active: None,
        next_id: 0,
    };
    let session = writer.start(selection()).await?;
    // Fill the real channel before the consumer runs, so saturation is
    // deterministic rather than dependent on OS thread scheduling.
    sender.try_send(data(SystemTime::now(), 1.0))?;
    sender.try_send(data(SystemTime::now(), 2.0))?;
    let worker = tokio::spawn(writer.run());
    timeout(WAIT, async {
        loop {
            if status.borrow().last_stop.is_some() {
                break;
            }
            status.changed().await?;
        }
        Ok::<(), watch::error::RecvError>(())
    })
    .await??;
    assert_eq!(status.borrow().phase, Phase::Inactive);
    assert_eq!(
        status
            .borrow()
            .last_stop
            .as_ref()
            .map(|report| report.reason),
        Some(StopReason::Saturation)
    );
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        2
    );
    assert!(!sender.is_closed());
    let (reply, response) = oneshot::channel();
    controls.send(Control::Play {
        selection: selection(),
        reply,
    })?;
    let next = timeout(WAIT, response).await???;
    assert_ne!(session.id, next.id);
    assert_eq!(
        status
            .borrow()
            .last_stop
            .as_ref()
            .map(|report| report.reason),
        Some(StopReason::Saturation)
    );
    let (reply, response) = oneshot::channel();
    controls.send(Control::Shutdown {
        at: SystemTime::now(),
        reply: Some(reply),
    })?;
    timeout(WAIT, response).await??;
    timeout(WAIT, worker).await??;
    assert_eq!(status.borrow().phase, Phase::Closed);
    Ok(())
}

#[test]
fn unexpected_exit_publishes_failure() {
    let (updates, status) = watch::channel(Status {
        phase: Phase::Starting,
        ..Status::default()
    });
    drop(ExitGuard(updates));
    assert_eq!(status.borrow().phase, Phase::Closed);
    assert!(
        status
            .borrow()
            .last_error
            .as_deref()
            .is_some_and(|error| error.contains("unexpectedly"))
    );
}

#[test]
fn dropping_pending_controls_releases_start_replies() -> TestResult {
    let (sender, receiver) = mpsc::unbounded_channel();
    let (reply, mut response) = oneshot::channel();
    sender.send(Control::Play {
        selection: selection(),
        reply,
    })?;
    drop(receiver);
    assert!(matches!(
        response.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
    Ok(())
}

#[tokio::test]
async fn events_use_at_for_elapsed_and_order_wall_timestamps() -> TestResult {
    let temp = tempfile::tempdir()?;
    let run = BackendRun::new(
        Config {
            logging_path: temp.path().into(),
            ..Config::default()
        },
        "adj",
    )?;
    let (adj, index) = definitions();
    let (_sender, input) = mpsc::channel(16);
    let (_controls, controls) = mpsc::unbounded_channel();
    let (updates, _status) = watch::channel(Status::default());
    let mut writer = Writer {
        run,
        input,
        controls,
        updates,
        status: Status::default(),
        catalog: Catalog::new(adj, index),
        options: WriterOptions::default(),
        active: None,
        next_id: 0,
    };
    let session = writer.start(selection()).await?;
    let origin = writer
        .active
        .as_ref()
        .ok_or("session was not opened")?
        .session
        .wall_origin();
    let at = origin + Duration::from_millis(35);
    let order = |at| ToLogging::OrderSent {
        at,
        board: Some(LCU),
        order: OrderPacket::new(AdjId(2001), vec![]),
    };
    // An old confirmation cannot leak into this session. A later one must
    // use its own stamp, even if the writer processes it immediately.
    assert!(!writer.write(&order(origin - Duration::from_secs(1)), None));
    assert!(!writer.write(&order(at), None));
    assert!(!writer.write(&data(origin - Duration::from_secs(1), 999.0), None));
    assert!(!writer.write(&data(at, 42.0), None));
    writer.stop(StopReason::Requested, at).await;
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?,
        "35000,LCU,backend,42\n"
    );
    let timestamp = jiff::Timestamp::try_from(at)?
        .in_tz("Europe/Madrid")?
        .strftime("%Y-%m-%dT%H-%M-%S%:z")
        .to_string();
    assert_eq!(
        fs::read_to_string(session.directory.join("order/order.csv"))?,
        format!(
            "35000,backend,LCU,2001,\"{{\"\"id\"\":2001,\"\"name\"\":\"\"Brake\"\",\"\"parameters\"\":[]}}\",{timestamp}\n"
        )
    );
    Ok(())
}

#[test]
fn protection_time_preserves_the_adj_duration_and_its_precision() -> TestResult {
    let temp = tempfile::tempdir()?;
    let (adj, index) = definitions();
    let catalog = Catalog::new(adj, index);
    let mut logger = ProtectionsLogger::open(temp.path(), &[LCU], &catalog)?;
    let (measurement, definition) = catalog.protection(LCU, ABOVE)?;
    let packet = ProtectionPacket {
        id: ABOVE,
        timestamp: short_timestamp(),
        value: Value::Number(55.0),
    };
    let cases = [
        (Duration::ZERO, "0"),
        (Duration::from_millis(500), "500ms"),
        (Duration::from_secs(1), "1000ms"),
        (Duration::from_micros(1500), "1500us"),
        (Duration::from_nanos(1501), "1501ns"),
        (Duration::from_nanos(1), "1ns"),
    ];
    for (time, _) in cases {
        // Changing the definition's duration must change the final CSV cell;
        // the instant and timestamp in the received event stay unchanged.
        let protection = Protection {
            time,
            ..*definition
        };
        logger.write(
            35000,
            catalog.board(LCU)?,
            &packet,
            measurement,
            &protection,
            u64::MAX,
        )?;
    }
    assert!(close_files(logger.into_files()).is_empty());
    let contents = fs::read_to_string(temp.path().join("protections/LCU.csv"))?;
    assert_eq!(contents.lines().count(), cases.len());
    for (row, (_, expected)) in contents.lines().zip(cases) {
        assert_eq!(row.split(',').count(), 11);
        assert!(row.starts_with("35000,LCU,backend,"));
        assert_eq!(row.rsplit(',').next(), Some(expected));
    }
    Ok(())
}

#[test]
fn orders_require_matching_index_metadata_before_writing() -> TestResult {
    let temp = tempfile::tempdir()?;
    let (adj, index) = definitions();
    let catalog = Catalog::new(adj, index);
    let mut files = SessionFiles::open(temp.path(), &selection(), &catalog)?;
    let sent = |board, id, values| ToLogging::OrderSent {
        at: SystemTime::now(),
        board,
        order: OrderPacket::new(AdjId(id), values),
    };
    assert!(matches!(
        catalog.validate(&sent(Some(LCU), 999, vec![])),
        Err(Error::UnknownPacket(_))
    ));
    assert!(matches!(
        catalog.validate(&sent(Some(LCU), TELEMETRY.0, vec![])),
        Err(Error::UnexpectedPacketType(_))
    ));
    assert!(matches!(
        catalog.validate(&sent(Some(PCU), 2000, vec![Value::Bool(true)])),
        Err(Error::PacketBoardMismatch { .. })
    ));
    assert!(
        catalog
            .validate(&sent(None, 2000, vec![Value::Bool(true)]))
            .is_err()
    );
    assert!(matches!(
        catalog.validate(&sent(None, 0, vec![Value::Bool(true)])),
        Err(Error::MeasurementCount(_))
    ));
    // Too few and too many values must fail before zip could silently drop a
    // parameter or its value, including at the file writer's own boundary.
    for values in [vec![], vec![Value::Bool(true), Value::Bool(false)]] {
        let incoming = sent(Some(LCU), 2000, values);
        assert!(matches!(
            catalog.validate(&incoming),
            Err(Error::MeasurementCount(_))
        ));
        assert!(matches!(
            files.write(time("2026-07-15T13:30:05Z")?, &incoming, u64::MAX, &catalog),
            Err(Error::MeasurementCount(_))
        ));
    }
    assert!(files.close().is_empty());
    assert!(fs::read(temp.path().join("order/order.csv"))?.is_empty());
    Ok(())
}
