use std::{
    fs,
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use serde_json::json;
use software_core::{logger::CsvFile, model::Value};

use super::*;
use crate::logging::{
    DataRecord, MeasurementKey, MessageRecord, OrderRecord, ProtectionRecord, Thresholds,
};

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

fn selection() -> SessionSelection {
    SessionSelection {
        measurements: vec![MeasurementKey {
            board: "LCU".into(),
            measurement_id: "speed".into(),
        }],
        connected_boards: vec!["LCU".into()],
        selected_variables: json!({"LCU": ["speed"]}),
    }
}

fn time(wall_time: &str) -> Result<RecordTime, jiff::Error> {
    Ok(RecordTime {
        session_id: SessionId(1),
        instant: u128::MAX,
        wall_time: wall_time.parse()?,
    })
}

#[test]
fn all_csv_formats_preserve_fields_without_headers() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut files = SessionFiles::open(temp.path(), &selection())?;
    let mut stamp = time("2026-07-15T13:30:05Z")?;
    stamp.instant = 35000;
    files.write(
        stamp,
        &Record::Data(DataRecord {
            from: "LCU".into(),
            to: "backend".into(),
            measurement_id: "speed".into(),
            value: Value::Number(12.5),
        }),
        u64::MAX,
    )?;
    files.write(
        stamp,
        &Record::Data(DataRecord {
            from: "LCU".into(),
            to: "backend".into(),
            measurement_id: "unselected".into(),
            value: Value::Bool(true),
        }),
        u64::MAX,
    )?;
    files.write(
        stamp,
        &Record::Order(OrderRecord {
            from: "backend".into(),
            to: "LCU".into(),
            id: "start".into(),
            payload: "{ \"mode\": \"run\" }".into(),
        }),
        u64::MAX,
    )?;
    let mut protection = ProtectionRecord {
        board: "LCU".into(),
        from: "LCU".into(),
        to: "backend".into(),
        protection_id: "42".into(),
        severity: "fault".into(),
        protection_type: "above".into(),
        thresholds: Thresholds::Single(Value::Number(50.0)),
        measurement_id: "temperature".into(),
        value: Value::Number(55.0),
        accumulated_time: Some("500ms".into()),
    };
    files.write(stamp, &Record::Protection(protection.clone()), u64::MAX)?;
    protection.protection_type = "range".into();
    protection.thresholds = Thresholds::Range {
        min: Value::Number(0.0),
        max: Value::Number(100.0),
    };
    protection.accumulated_time = None;
    files.write(stamp, &Record::Protection(protection), u64::MAX)?;
    files.write(
        stamp,
        &Record::Message(MessageRecord {
            from: "LCU".into(),
            to: "backend".into(),
            board: "LCU".into(),
            source: "control.cpp:123".into(),
            severity: "fault".into(),
            message: "failed, \"overload\"\nagain".into(),
        }),
        u64::MAX,
    )?;
    assert!(files.close().is_empty());
    assert_eq!(
        fs::read_to_string(temp.path().join("data/LCU/speed.csv"))?,
        "35000,LCU,backend,12.5\n"
    );
    assert!(!temp.path().join("data/LCU/unselected.csv").exists());
    assert_eq!(
        fs::read_to_string(temp.path().join("order/order.csv"))?,
        "35000,backend,LCU,start,\"{ \"\"mode\"\": \"\"run\"\" }\",2026-07-15T15-30-05+02:00\n"
    );
    assert_eq!(
        fs::read_to_string(temp.path().join("protections/LCU.csv"))?,
        "35000,LCU,backend,42,fault,above,50,,temperature,55,500ms\n35000,LCU,backend,42,fault,range,0,100,temperature,55,0\n"
    );
    assert_eq!(
        fs::read_to_string(temp.path().join("messages/messages.csv"))?,
        "35000,LCU,backend,LCU,control.cpp:123,fault,\"failed, \"\"overload\"\"\nagain\"\n"
    );
    Ok(())
}

#[test]
fn winter_order_offset_and_large_integer_instants_are_preserved() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut files = SessionFiles::open(temp.path(), &selection())?;
    files.write(
        time("2026-11-27T14:30:05Z")?,
        &Record::Order(OrderRecord {
            from: "backend".into(),
            to: "LCU".into(),
            id: "off".into(),
            payload: "{}".into(),
        }),
        u64::MAX,
    )?;
    assert!(files.close().is_empty());
    assert_eq!(
        fs::read_to_string(temp.path().join("order/order.csv"))?,
        format!(
            "{},backend,LCU,off,{{}},2026-11-27T15-30-05+01:00\n",
            u128::MAX
        )
    );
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
    let errors = close_files(files.into_iter());
    assert_eq!(errors.len(), 1);
    assert!(first.load(Ordering::SeqCst));
    assert!(second.load(Ordering::SeqCst));
    Ok(())
}

#[test]
fn unexpected_exit_releases_queued_start_replies() {
    let shared = Arc::new(Shared::new(2));
    let (reply, mut response) = tokio::sync::oneshot::channel();
    {
        let mut state = shared.lock();
        state.phase = Phase::Starting;
        state.queue.push_back(Command::Start {
            id: SessionId(1),
            selection: selection(),
            reply,
        });
    }
    drop(ExitGuard(shared.clone()));
    assert_eq!(shared.lock().phase, Phase::Closed);
    assert!(matches!(
        response.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
}
