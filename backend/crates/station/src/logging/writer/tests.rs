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
    model::{AdjId, MessagePacket, OrderPacket},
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
    // The current event contract cannot supply the original frontend JSON.
    assert!(fs::read(temp.path().join("order/order.csv"))?.is_empty());
    assert_eq!(
        fs::read_to_string(temp.path().join("protections/LCU.csv"))?,
        format!(
            "35000,LCU,backend,{},fault,above,50,,3002,55,\n35000,LCU,backend,{},warning,range,0,100,3002,105,0\n",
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
fn order_formatter_preserves_original_json_summer_and_winter_offsets_and_large_instants()
-> TestResult {
    let temp = tempfile::tempdir()?;
    let mut orders = OrderLogger::open(temp.path())?;
    let mut summer = time("2026-07-15T13:30:05Z")?;
    summer.instant = 35000;
    // Exercise the formatter directly; OrderSent cannot yet supply this JSON.
    orders.write(
        summer,
        AdjId(2000),
        "LCU",
        "{ \"mode\": \"run\" }",
        u64::MAX,
    )?;
    orders.write(
        time("2026-11-27T14:30:05Z")?,
        AdjId(2001),
        "LCU",
        "{}",
        u64::MAX,
    )?;
    orders.file.close()?;
    assert_eq!(
        fs::read_to_string(temp.path().join("order/order.csv"))?,
        format!(
            "35000,backend,LCU,2000,\"{{ \"\"mode\"\": \"\"run\"\" }}\",2026-07-15T15-30-05+02:00\n{},backend,LCU,2001,{{}},2026-11-27T15-30-05+01:00\n",
            u128::MAX
        )
    );
    Ok(())
}

#[test]
fn pending_order_contract_is_reported_without_writing_a_row() -> TestResult {
    let temp = tempfile::tempdir()?;
    let (adj, index) = definitions();
    let catalog = Catalog::new(adj, index);
    let mut files = SessionFiles::open(temp.path(), &selection(), &catalog)?;
    let order = ToLogging::OrderSent {
        at: SystemTime::now(),
        board: Some(LCU),
        order: OrderPacket::new(AdjId(2000), vec![]),
    };
    assert!(matches!(
        files.write(time("2026-11-27T14:30:05Z")?, &order, u64::MAX, &catalog),
        Err(Error::OrderContractPending)
    ));
    assert!(files.close().is_empty());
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
        order_contract_reported: false,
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
