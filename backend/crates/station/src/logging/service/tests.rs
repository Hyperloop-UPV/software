//! Lifecycle tests using the real ToLogging channel, ADJ and protocol index.

use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};
use tokio::time::{sleep, timeout};

use super::*;
use crate::logging::{Config, MeasurementKey, TimeUnit, test_support::*};
use software_core::{
    model::{AdjId, DataPacket, OrderPacket, Packet},
    net::Event,
};

type Fixture = (tempfile::TempDir, Logging, mpsc::Sender<ToLogging>);

fn logging(options: WriterOptions) -> Result<Fixture, Box<dyn std::error::Error + Send + Sync>> {
    logging_with_capacity(options, 1024)
}

fn logging_with_capacity(
    options: WriterOptions,
    capacity: usize,
) -> Result<Fixture, Box<dyn std::error::Error + Send + Sync>> {
    let temp = tempfile::tempdir()?;
    let (adj, index) = definitions();
    let run = BackendRun::new_at(
        Config {
            logging_path: temp.path().into(),
            time_unit: TimeUnit::Microseconds,
        },
        "adj",
        "2026-11-27T14:30:00Z".parse()?,
    )?;
    let (sender, receiver) = mpsc::channel(capacity);
    let logger = Logging::new(run, adj, index, receiver, options)?;
    Ok((temp, logger, sender))
}

async fn visible(path: &Path) -> TestResult {
    timeout(WAIT, async {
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
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    for n in 0..200 {
        sender.send(data(SystemTime::now(), f64::from(n))).await?;
    }
    let first_stop = timeout(WAIT, logger.stop()).await??;
    assert_eq!(
        first_stop.as_ref().map(|r| r.reason),
        Some(StopReason::Requested)
    );
    assert_eq!(first_stop, logger.stop().await?);
    let text = fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?;
    assert_eq!(text.lines().count(), 200);
    assert!(text.ends_with(",LCU,backend,199\n"));
    assert!(!session.directory.join("data/LCU/unselected.csv").exists());
    // Inactive logging must keep event's receiver alive.
    sender.send(data(SystemTime::now(), 999.0)).await?;
    logger.shutdown().await?;
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?,
        text
    );
    Ok(())
}

#[tokio::test]
async fn double_play_preserves_session_and_old_receptions_cannot_enter_a_new_one() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let first = logger.play(selection()).await?;
    let old_reception = SystemTime::now();
    sender.send(data(old_reception, 1.0)).await?;
    assert_eq!(
        first,
        logger
            .play(SessionSelection {
                measurements: vec![],
                connected_boards: vec![],
                selected_variables: serde_json::json!([])
            })
            .await?
    );
    assert_eq!(
        logger.emergency_stop().await?.map(|r| r.reason),
        Some(StopReason::Emergency)
    );
    let second = logger.play(selection()).await?;
    assert_ne!(first.id, second.id);
    sender.send(data(old_reception, 99.0)).await?;
    sender.send(data(SystemTime::now(), 2.0)).await?;
    logger.stop().await?;
    let text = fs::read_to_string(second.directory.join("data/LCU/speed.csv"))?;
    assert_eq!(text.lines().count(), 1);
    assert!(text.ends_with(",LCU,backend,2\n"));
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn selection_can_change_between_sessions() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    logger.play(selection()).await?;
    sender.send(data(SystemTime::now(), 1.0)).await?;
    logger.stop().await?;
    let mut next = selection();
    next.measurements = vec![MeasurementKey {
        board: LCU,
        measurement_id: UNSELECTED,
    }];
    next.selected_variables = serde_json::json!({"LCU": ["unselected"]});
    let session = logger.play(next).await?;
    sender.send(data(SystemTime::now(), 2.0)).await?;
    logger.stop().await?;
    let data_dir = session.directory.join("data/LCU");
    assert_eq!(
        fs::read_to_string(data_dir.join("unselected.csv"))?
            .lines()
            .count(),
        1
    );
    let metadata: serde_json::Value =
        software_core::logger::read_json(session.directory.join("logger_settings.json"))?;
    assert_eq!(
        metadata["selected_variables"],
        serde_json::json!({"LCU": ["unselected"]})
    );
    assert_eq!(metadata["date"], session.date);
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn stopping_a_one_slot_data_channel_never_needs_an_extra_data_slot() -> TestResult {
    let (_temp, logger, sender) = logging_with_capacity(WriterOptions::default(), 1)?;
    let session = logger.play(selection()).await?;
    sender.try_send(data(SystemTime::now(), 1.0))?;
    let report = timeout(WAIT, logger.stop()).await??;
    // Either the control or the full-channel observation may win this race.
    assert!(matches!(
        report.map(|r| r.reason),
        Some(StopReason::Requested | StopReason::Saturation)
    ));
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        1
    );
    assert!(!sender.is_closed());
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn periodic_flush_persists_a_buffered_tail_without_stopping() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions {
        flush_interval: Duration::from_millis(20),
        flush_bytes: u64::MAX,
    })?;
    let session = logger.play(selection()).await?;
    sender.send(data(SystemTime::now(), 1.0)).await?;
    visible(&session.directory.join("data/LCU/speed.csv")).await?;
    assert_eq!(logger.status().phase, Phase::Recording);
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn byte_threshold_flushes_without_waiting_for_the_timer() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions {
        flush_interval: Duration::from_secs(60),
        flush_bytes: 1,
    })?;
    let session = logger.play(selection()).await?;
    sender.send(data(SystemTime::now(), 1.0)).await?;
    visible(&session.directory.join("data/LCU/speed.csv")).await?;
    assert_eq!(logger.status().phase, Phase::Recording);
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn concurrent_producers_are_drained_before_shutdown() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    let mut producers = tokio::task::JoinSet::new();
    for producer in 0..8 {
        let sender = sender.clone();
        producers.spawn(async move {
            for n in 0..100 {
                sender
                    .send(data(SystemTime::now(), f64::from(producer * 100 + n)))
                    .await?;
            }
            Ok::<(), mpsc::error::SendError<ToLogging>>(())
        });
    }
    while let Some(result) = producers.join_next().await {
        result??;
    }
    timeout(WAIT, logger.shutdown()).await??;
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
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let mut selected = selection();
    selected.connected_boards.clear(); // Keep protection files unopened until the event.
    let session = logger.play(selected).await?;
    let protections = session.directory.join("protections");
    fs::remove_dir(&protections)?;
    fs::write(&protections, "not a directory")?;
    sender.send(data(SystemTime::now(), 7.0)).await?;
    sender
        .send(protection(PCU, AdjId((1 << 13) | 3003), 55.0))
        .await?;
    assert!(matches!(
        timeout(WAIT, logger.stop()).await?,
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
    // Remove the obstruction even if the next session has a different second.
    fs::remove_file(protections)?;
    logger.play(selection()).await?;
    sender.send(data(SystemTime::now(), 8.0)).await?;
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn invalid_selection_is_rejected_before_replacing_existing_files() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    sender.send(data(SystemTime::now(), 1.0)).await?;
    logger.stop().await?;
    let file = session.directory.join("data/LCU/speed.csv");
    let before = fs::read(&file)?;
    let mut invalid = selection();
    invalid.measurements[0].measurement_id = AdjId(7000);
    assert!(matches!(
        logger.play(invalid).await,
        Err(Error::UnknownMeasurement { .. })
    ));
    assert_eq!(fs::read(file)?, before);
    assert_eq!(logger.status().phase, Phase::Inactive);
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn an_abandoned_start_reply_does_not_prevent_emergency_stop_or_restart() -> TestResult {
    let (_temp, logger, _sender) = logging(WriterOptions::default())?;
    let (reply, response) = oneshot::channel();
    drop(response);
    logger.controls.send(Control::Play {
        selection: selection(),
        reply,
    })?;
    let report = timeout(WAIT, logger.emergency_stop()).await??;
    let first_id = report.as_ref().ok_or("start was not processed")?.session.id;
    assert_eq!(report.map(|r| r.reason), Some(StopReason::Emergency));
    assert!(logger.play(selection()).await?.id.get() > first_id.get());
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn drop_is_a_fallback_drain_when_explicit_shutdown_was_missed() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    for n in 0..100 {
        sender.send(data(SystemTime::now(), f64::from(n))).await?;
    }
    drop(logger);
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        100
    );
    assert!(sender.is_closed());
    Ok(())
}

#[tokio::test]
async fn controls_can_run_in_spawned_application_tasks() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let logger = Arc::new(logger);
    let controller = logger.clone();
    let session = tokio::spawn(async move { controller.play(selection()).await }).await??;
    sender.send(data(SystemTime::now(), 1.0)).await?;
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

#[tokio::test]
async fn stop_drains_a_finite_prefix_while_the_producer_keeps_sending() -> TestResult {
    use std::{
        future::{Future, poll_fn},
        task::Poll,
    };
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    for n in 0..128 {
        sender.send(data(SystemTime::now(), f64::from(n))).await?;
    }
    let mut stopping = Box::pin(logger.stop());
    let completed = poll_fn(|cx| {
        Poll::Ready(match stopping.as_mut().poll(cx) {
            Poll::Ready(result) => Some(result),
            Poll::Pending => None,
        })
    })
    .await;
    for _ in 0..1024 {
        sender.send(data(SystemTime::now(), 999.0)).await?;
    }
    let report = match completed {
        Some(result) => result?,
        None => timeout(WAIT, stopping).await??,
    };
    assert_eq!(report.map(|r| r.reason), Some(StopReason::Requested));
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        128
    );
    assert!(!sender.is_closed());
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn input_closure_flushes_the_session_and_releases_the_worker() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    let mut updates = logger.subscribe();
    for n in 0..128 {
        sender.send(data(SystemTime::now(), f64::from(n))).await?;
    }
    drop(sender);
    timeout(WAIT, async {
        while logger.status().phase != Phase::Closed {
            if updates.changed().await.is_err() {
                break;
            }
        }
        Ok::<(), Error>(())
    })
    .await??;
    logger.shutdown().await?;
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        128
    );
    Ok(())
}

#[tokio::test]
async fn invalid_packets_and_received_orders_do_not_write_partial_or_duplicate_rows() -> TestResult
{
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    sender
        .send(received(
            LCU,
            SystemTime::now(),
            Event::Received(Packet::Data(DataPacket::new(TELEMETRY, vec![]))),
        ))
        .await?;
    sender
        .send(received(
            PCU,
            SystemTime::now(),
            Event::Received(Packet::Data(DataPacket::new(TELEMETRY, vec![]))),
        ))
        .await?;
    sender
        .send(received(LCU, SystemTime::now(), Event::Connected))
        .await?;
    sender
        .send(received(
            LCU,
            SystemTime::now(),
            Event::Received(Packet::Order(OrderPacket::new(AdjId(2000), vec![]))),
        ))
        .await?;
    sender.send(data(SystemTime::now(), 42.0)).await?;
    logger.stop().await?;
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        1
    );
    assert!(fs::read(session.directory.join("order/order.csv"))?.is_empty());
    logger.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn event_routes_to_the_real_logger_across_session_stop_and_restart() -> TestResult {
    use crate::event::{self, ToPipeline};
    use software_core::{
        model::{Measurement, MeasurementKind, PacketDef, PacketType, Port},
        net::tcp::{self, Backoff, BoardLink, TcpConfig},
        protocol::Index,
    };
    use tokio::{io::AsyncReadExt, net::TcpListener};

    let temp = tempfile::tempdir()?;
    let (mut adj, _) = definitions();
    // The real TCP sender resolves and encodes the order against the ADJ.
    Arc::make_mut(&mut adj)
        .pod_data
        .boards
        .get_mut(&LCU)
        .ok_or("missing LCU")?
        .packets
        .insert(
            AdjId(2000),
            PacketDef {
                id: AdjId(2000),
                board: LCU,
                name: "Enable".into(),
                packet_type: PacketType::Order(vec![Measurement {
                    id: AdjId(4000),
                    alias: "enable_command".into(),
                    name: "Enable".into(),
                    display_units: String::new(),
                    kind: MeasurementKind::Boolean,
                    protections: vec![],
                }]),
            },
        );
    let index = Arc::new(Index::new(&adj.pod_data, Some(&adj.info.message_levels)));
    let pod_data = Arc::new(adj.pod_data.clone());
    let config = event::EventConfig::default();
    let event::Channels {
        udp,
        tcp,
        event: ends,
        orders,
        problems,
        logging: input,
        mut pipeline,
    } = event::channels(&config);
    let run = BackendRun::new(
        Config {
            logging_path: temp.path().into(),
            ..Config::default()
        },
        "adj",
    )?;
    let logger = Logging::new(run, adj, index.clone(), input, WriterOptions::default())?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let (clients, tasks) = tcp::spawn_managed(
        TcpConfig {
            boards: vec![BoardLink {
                board: LCU,
                addr: listener.local_addr()?,
                local_port: Port(0),
            }],
            connect_timeout: WAIT,
            write_timeout: WAIT,
            keep_alive: Duration::ZERO,
            backoff: Backoff::new(10, 100),
        },
        index.clone(),
        tcp.clone(),
    );
    // The clients retain network senders: explicit shutdown avoids waiting for
    // channel closure while event itself still owns those clients.
    let (stop_event, shutdown) = oneshot::channel();
    let event_task = event::spawn_with_shutdown(
        config,
        ends,
        pod_data,
        index,
        Some(Arc::new(clients)),
        shutdown,
    );
    let (mut peer, _) = timeout(WAIT, listener.accept()).await??;
    match timeout(WAIT, pipeline.recv()).await? {
        Some(ToPipeline::Received(notification)) => {
            assert_eq!(notification.board, LCU);
            assert!(matches!(notification.event, Event::Connected));
        }
        other => return Err(format!("expected TCP connection, got {other:?}").into()),
    }

    for recording in [true, false, true] {
        let session = if recording {
            Some(logger.play(selection()).await?)
        } else {
            None
        };
        for n in 0..4 {
            udp.notify(
                LCU,
                Event::Received(Packet::Data(DataPacket::new(
                    TELEMETRY,
                    vec![
                        software_core::model::Value::Number(f64::from(n)),
                        software_core::model::Value::Number(999.0),
                    ],
                ))),
            )
            .await?;
        }
        // Router sends to logging before pipeline. Receiving these four proves
        // that all four passed through event's real logging sender.
        for _ in 0..4 {
            assert!(matches!(
                timeout(WAIT, pipeline.recv()).await?,
                Some(ToPipeline::Received(_))
            ));
        }
        if let Some(session) = session {
            logger.stop().await?;
            assert_eq!(
                fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
                    .lines()
                    .count(),
                4
            );
        }
        assert!(!event_task.is_finished());
    }
    let session = logger.play(selection()).await?;
    orders
        .send(OrderPacket::new(
            AdjId(2000),
            vec![software_core::model::Value::Bool(true)],
        ))
        .await?;
    let confirmed_at = match timeout(WAIT, pipeline.recv()).await? {
        Some(ToPipeline::OrderSent { at, .. }) => at,
        other => return Err(format!("expected a confirmed order, got {other:?}").into()),
    };
    let mut bytes = [0; 3];
    timeout(WAIT, peer.read_exact(&mut bytes)).await??;
    assert_eq!(bytes, [0xd0, 0x07, 1]); // ID 2000, boolean true.
    logger.stop().await?;
    let timestamp = jiff::Timestamp::try_from(confirmed_at)?
        .in_tz("Europe/Madrid")?
        .strftime("%Y-%m-%dT%H-%M-%S%:z")
        .to_string();
    let contents = fs::read_to_string(session.directory.join("order/order.csv"))?;
    assert_eq!(contents.lines().count(), 1);
    assert!(contents.ends_with(&format!(
        ",backend,LCU,2000,\"{{\"\"id\"\":2000,\"\"name\"\":\"\"Enable\"\",\"\"parameters\"\":[{{\"\"id\"\":4000,\"\"alias\"\":\"\"enabled_command\"\",\"\"type\"\":\"\"bool\"\",\"\"value\"\":true}}]}}\",{timestamp}\n"
    )));
    drop((udp, tcp, orders, problems));
    timeout(WAIT, tasks.shutdown()).await?;
    let _ = stop_event.send(());
    assert!(matches!(
        timeout(WAIT, event_task).await??,
        event::Stop::Requested
    ));
    timeout(WAIT, logger.shutdown()).await??;
    assert_eq!(logger.status().phase, Phase::Closed);
    Ok(())
}

#[tokio::test]
async fn an_unrepresentable_order_payload_stops_recording_and_flushes_healthy_files() -> TestResult
{
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    let session = logger.play(selection()).await?;
    sender.send(data(SystemTime::now(), 7.0)).await?;
    sender
        .send(ToLogging::OrderSent {
            at: SystemTime::now(),
            board: Some(LCU),
            order: OrderPacket::new(
                AdjId(2002),
                vec![software_core::model::Value::Number(f64::NAN)],
            ),
        })
        .await?;
    assert!(matches!(
        timeout(WAIT, logger.stop()).await?,
        Err(Error::RecordingFailed(_))
    ));
    assert_eq!(
        logger.status().last_stop.map(|report| report.reason),
        Some(StopReason::WriteError)
    );
    assert!(fs::read(session.directory.join("order/order.csv"))?.is_empty());
    assert!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .ends_with(",LCU,backend,7\n")
    );
    assert!(matches!(
        logger.shutdown().await,
        Err(Error::RecordingFailed(_))
    ));
    Ok(())
}

#[tokio::test]
async fn metrics_distinguish_events_rows_invalid_and_inactive_input() -> TestResult {
    let (_temp, logger, sender) = logging(WriterOptions::default())?;
    sender.send(data(SystemTime::now(), 999.0)).await?;
    let mut selected = selection();
    selected.measurements.push(MeasurementKey {
        board: LCU,
        measurement_id: UNSELECTED,
    });
    logger.play(selected).await?;
    sender.send(data(SystemTime::now(), 42.0)).await?;
    sender
        .send(received(
            LCU,
            SystemTime::now(),
            Event::Received(Packet::Data(DataPacket::new(TELEMETRY, vec![]))),
        ))
        .await?;
    sender.send(data(SystemTime::UNIX_EPOCH, 0.0)).await?;
    sender
        .send(received(LCU, SystemTime::now(), Event::Connected))
        .await?;
    logger.stop().await?;
    let metrics = logger.status().metrics;
    assert_eq!(metrics.events_consumed, 5);
    assert_eq!(metrics.rows_written, 2);
    assert_eq!(metrics.skipped_events, 3);
    assert_eq!(metrics.invalid_events, 1);
    assert_eq!(metrics.queue_capacity, 1024);
    assert!(metrics.queue_peak <= metrics.queue_capacity);
    logger.shutdown().await?;
    assert_eq!(logger.status().metrics.rows_written, 2);
    Ok(())
}
