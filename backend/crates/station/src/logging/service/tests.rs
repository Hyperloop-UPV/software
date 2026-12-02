use std::{fs, path::Path};

use serde_json::json;
use software_core::model::Value;
use tokio::time::{sleep, timeout};

use super::*;
use crate::logging::{Config, DataRecord, MeasurementKey, ProtectionRecord, Thresholds};

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

fn selection() -> SessionSelection {
    SessionSelection {
        measurements: vec![MeasurementKey {
            board: "LCU".into(),
            measurement_id: "speed".into(),
        }],
        connected_boards: Vec::new(),
        selected_variables: json!({"LCU": ["speed"]}),
    }
}

fn data(value: f64) -> Record {
    Record::Data(DataRecord {
        from: "LCU".into(),
        to: "backend".into(),
        measurement_id: "speed".into(),
        value: Value::Number(value),
    })
}

fn logging(
    options: WriterOptions,
) -> Result<(tempfile::TempDir, Logging), Box<dyn std::error::Error + Send + Sync>> {
    let temp = tempfile::tempdir()?;
    let run = BackendRun::new_at(
        Config {
            logging_path: temp.path().to_path_buf(),
            time_unit: TimeUnit::Microseconds,
        },
        "adj",
        "2026-11-27T14:30:00Z".parse()?,
    )?;
    let logger = Logging::new(run, options)?;
    Ok((temp, logger))
}

async fn visible(path: &Path) -> TestResult {
    timeout(Duration::from_secs(3), async {
        loop {
            if !fs::read_to_string(path)?.is_empty() {
                return Ok::<(), std::io::Error>(());
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn stop_drains_records_filters_selection_and_is_idempotent() -> TestResult {
    let (_temp, logger) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    let stamp = logger.capture()?;
    for n in 0..200 {
        assert_eq!(
            logger.record_at(stamp, data(f64::from(n)))?,
            RecordOutcome::Accepted
        );
    }
    assert_eq!(
        logger.record_at(
            stamp,
            Record::Data(DataRecord {
                from: "LCU".into(),
                to: "backend".into(),
                measurement_id: "unselected".into(),
                value: Value::Bool(true),
            })
        )?,
        RecordOutcome::Filtered
    );
    let first_stop = timeout(Duration::from_secs(3), logger.stop()).await??;
    assert_eq!(
        first_stop.as_ref().map(|r| r.reason),
        Some(StopReason::Requested)
    );
    assert_eq!(first_stop, logger.stop().await?);
    let text = fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?;
    assert_eq!(text.lines().count(), 200);
    assert!(text.ends_with(",LCU,backend,199\n"));
    assert!(!session.directory.join("data/LCU/unselected.csv").exists());
    assert!(matches!(logger.record(data(1.0)), Err(Error::NotRecording)));
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn double_play_preserves_session_and_old_tokens_cannot_enter_a_new_one() -> TestResult {
    let (_temp, logger) = logging(WriterOptions::default())?;
    let first = logger.play(selection()).await?;
    let stamp = logger.capture()?;
    logger.record_at(stamp, data(1.0))?;
    assert_eq!(
        first,
        logger
            .play(SessionSelection {
                measurements: Vec::new(),
                connected_boards: Vec::new(),
                selected_variables: json!([]),
            })
            .await?
    );
    logger.emergency_stop().await?;
    assert_eq!(
        logger.status().last_stop.map(|r| r.reason),
        Some(StopReason::Emergency)
    );
    let second = logger.play(selection()).await?;
    assert_ne!(first.id, second.id);
    assert!(matches!(
        logger.record_at(stamp, data(99.0)),
        Err(Error::SessionChanged)
    ));
    logger.record(data(2.0))?;
    logger.stop().await?;
    let text = fs::read_to_string(second.directory.join("data/LCU/speed.csv"))?;
    assert_eq!(text.lines().count(), 1);
    assert!(text.ends_with(",LCU,backend,2\n"));
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn full_queue_reserves_stop_admission_and_drains_every_accepted_record() -> TestResult {
    let (_temp, logger) = logging(WriterOptions {
        queue_capacity: 2,
        ..WriterOptions::default()
    })?;
    let session = logger.play(selection()).await?;
    let stamp = logger.capture()?;
    let mut notifications = logger.subscribe();
    {
        // Hold the admission lock so the writer cannot consume the test queue.
        let mut state = logger.shared.lock();
        assert_eq!(
            logger.shared.admit(&mut state, stamp, data(1.0))?,
            RecordOutcome::Accepted
        );
        assert_eq!(
            logger.shared.admit(&mut state, stamp, data(2.0))?,
            RecordOutcome::Accepted
        );
        assert!(matches!(
            logger.shared.admit(&mut state, stamp, data(3.0)),
            Err(Error::QueueFull)
        ));
        assert_eq!(state.phase, Phase::Stopping);
        assert_eq!(state.queued_records, 2);
        assert!(matches!(state.queue.back(), Some(Command::Stop)));
    }
    let report = timeout(Duration::from_secs(3), logger.stop()).await??;
    assert_eq!(
        report.as_ref().map(|r| r.reason),
        Some(StopReason::Saturation)
    );
    let status = timeout(Duration::from_secs(3), notifications.changed()).await??;
    assert_eq!(
        status.last_stop.map(|r| r.reason),
        Some(StopReason::Saturation)
    );
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        2
    );
    logger.play(selection()).await?;
    assert_eq!(
        logger.status().last_stop.map(|r| r.reason),
        Some(StopReason::Saturation)
    );
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn periodic_flush_persists_a_buffered_tail_without_stopping() -> TestResult {
    let (_temp, logger) = logging(WriterOptions {
        flush_interval: Duration::from_millis(20),
        flush_bytes: u64::MAX,
        ..WriterOptions::default()
    })?;
    let session = logger.play(selection()).await?;
    logger.record(data(1.0))?;
    visible(&session.directory.join("data/LCU/speed.csv")).await?;
    assert_eq!(logger.status().phase, Phase::Recording);
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn byte_threshold_flushes_without_waiting_for_the_timer() -> TestResult {
    let (_temp, logger) = logging(WriterOptions {
        flush_interval: Duration::from_secs(60),
        flush_bytes: 1,
        ..WriterOptions::default()
    })?;
    let session = logger.play(selection()).await?;
    logger.record(data(1.0))?;
    visible(&session.directory.join("data/LCU/speed.csv")).await?;
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn concurrent_producers_are_drained_before_shutdown() -> TestResult {
    let (_temp, logger) = logging(WriterOptions {
        queue_capacity: 1024,
        ..WriterOptions::default()
    })?;
    let session = logger.play(selection()).await?;
    std::thread::scope(|scope| -> TestResult {
        let workers: Vec<_> = (0..8)
            .map(|producer| {
                let logger = &logger;
                scope.spawn(move || -> Result<(), Error> {
                    for n in 0..100 {
                        logger.record(data(f64::from(producer * 100 + n)))?;
                    }
                    Ok(())
                })
            })
            .collect();
        for worker in workers {
            worker.join().map_err(|_| "producer panicked")??;
        }
        Ok(())
    })?;
    timeout(Duration::from_secs(3), logger.shutdown()).await??;
    assert_eq!(logger.status().phase, Phase::Closed);
    let text = fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?;
    assert_eq!(text.lines().count(), 800);
    let unique: std::collections::HashSet<_> = text
        .lines()
        .filter_map(|line| line.rsplit(',').next())
        .collect();
    assert_eq!(unique.len(), 800);
    assert!(matches!(
        logger.play(selection()).await,
        Err(Error::WorkerClosed)
    ));
    Ok(())
}

#[tokio::test]
async fn write_failure_stops_with_an_error_and_closes_the_other_files() -> TestResult {
    let (_temp, logger) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    let protections = session.directory.join("protections");
    fs::remove_dir(&protections)?;
    fs::write(&protections, "not a directory")?;
    let stamp = logger.capture()?;
    {
        let mut state = logger.shared.lock();
        logger.shared.admit(
            &mut state,
            stamp,
            Record::Protection(ProtectionRecord {
                board: "PCU".into(),
                from: "PCU".into(),
                to: "backend".into(),
                protection_id: "1".into(),
                severity: "fault".into(),
                protection_type: "above".into(),
                thresholds: Thresholds::Single(Value::Number(1.0)),
                measurement_id: "temperature".into(),
                value: Value::Number(2.0),
                accumulated_time: None,
            }),
        )?;
        logger.shared.admit(&mut state, stamp, data(7.0))?;
    }
    assert!(matches!(
        timeout(Duration::from_secs(3), logger.stop()).await?,
        Err(Error::RecordingFailed(_))
    ));
    assert_eq!(
        logger.status().last_stop.map(|r| r.reason),
        Some(StopReason::WriteError)
    );
    assert!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .ends_with(",LCU,backend,7\n")
    );
    // A later session can recover; its replacement removes the blocking file.
    logger.play(selection()).await?;
    logger.record(data(8.0))?;
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn invalid_selection_is_rejected_before_replacing_existing_files() -> TestResult {
    let (_temp, logger) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    logger.record(data(1.0))?;
    logger.stop().await?;
    let before = fs::read(session.directory.join("data/LCU/speed.csv"))?;
    let mut invalid = selection();
    invalid.measurements[0].measurement_id = "../escape".into();
    assert!(matches!(
        logger.play(invalid).await,
        Err(Error::InvalidName(_))
    ));
    assert_eq!(
        fs::read(session.directory.join("data/LCU/speed.csv"))?,
        before
    );
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn an_abandoned_start_reply_does_not_prevent_emergency_stop_or_restart() -> TestResult {
    let (_temp, logger) = logging(WriterOptions::default())?;
    let (reply, response) = oneshot::channel();
    drop(response);
    {
        let mut state = logger.shared.lock();
        state.phase = Phase::Starting;
        state.next_id = 1;
        state.queue.push_back(Command::Start {
            id: SessionId(1),
            selection: selection(),
            reply,
        });
        logger.shared.publish();
        logger.shared.ready.notify_one();
    }
    let report = timeout(Duration::from_secs(3), logger.emergency_stop()).await??;
    assert_eq!(report.map(|r| r.reason), Some(StopReason::Emergency));
    assert_eq!(logger.play(selection()).await?.id, SessionId(2));
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn drop_is_a_fallback_drain_when_explicit_shutdown_was_missed() -> TestResult {
    let (_temp, logger) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    for n in 0..100 {
        logger.record(data(f64::from(n)))?;
    }
    drop(logger);
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        100
    );
    Ok(())
}

#[tokio::test]
async fn controls_can_run_in_spawned_application_tasks() -> TestResult {
    let (_temp, logger) = logging(WriterOptions::default())?;
    let logger = Arc::new(logger);
    let controller = logger.clone();
    let session = tokio::spawn(async move { controller.play(selection()).await }).await??;
    logger.record(data(1.0))?;
    let controller = logger.clone();
    tokio::spawn(async move { controller.emergency_stop().await }).await??;
    assert!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .ends_with(",LCU,backend,1\n")
    );
    let controller = logger.clone();
    tokio::spawn(async move { controller.shutdown().await }).await??;
    Ok(())
}
