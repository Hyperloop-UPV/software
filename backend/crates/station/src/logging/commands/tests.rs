use std::{fs, time::SystemTime};

use tokio::{sync::watch, time::timeout};

use super::*;
use crate::{
    logging::{BackendRun, Config, WriterOptions, test_support::*},
    websocket::broker::Broker,
};

#[test]
fn without_a_selection_every_data_measurement_of_every_board_is_recorded() {
    let (pod_data, _) = definitions();
    let selection = Names::new(&pod_data).selection(None);
    let mut measurements = selection.measurements.clone();
    measurements.sort_by_key(|key| key.measurement_id.0);
    assert_eq!(
        measurements,
        [
            MeasurementKey {
                board: LCU,
                measurement_id: SPEED
            },
            MeasurementKey {
                board: LCU,
                measurement_id: UNSELECTED
            },
        ]
    );
    let mut boards = selection.connected_boards.clone();
    boards.sort_by_key(|board| board.0);
    assert_eq!(boards, [LCU, PCU]);
    assert_eq!(
        selection.selected_variables,
        serde_json::json!(["LCU/speed", "LCU/unselected"])
    );
}

#[test]
fn unknown_and_repeated_names_are_skipped() {
    let (pod_data, _) = definitions();
    let requested = ["LCU/speed", "LCU/nope", "PCU/speed", "LCU/speed"].map(String::from);
    let selection = Names::new(&pod_data).selection(Some(&requested));
    assert_eq!(
        selection.measurements,
        [MeasurementKey {
            board: LCU,
            measurement_id: SPEED
        }]
    );
    assert_eq!(
        selection.selected_variables,
        serde_json::json!(["LCU/speed"])
    );
    // An empty selection is a choice: no measurement files.
    assert!(
        Names::new(&pod_data)
            .selection(Some(&[]))
            .measurements
            .is_empty()
    );
}

async fn answer(
    logger: &mut watch::Receiver<LoggerResponse>,
) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
    timeout(WAIT, logger.changed()).await??;
    Ok(logger.borrow_and_update().0)
}

#[tokio::test]
async fn the_front_starts_and_stops_sessions_and_every_enable_is_answered() -> TestResult {
    let temp = tempfile::tempdir()?;
    let (pod_data, index) = definitions();
    let run = BackendRun::new(
        Config {
            logging_path: temp.path().into(),
            ..Config::default()
        },
        "adj",
    )?;
    let (input, receiver) = mpsc::channel(16);
    let (notices, _notices) = mpsc::channel(4);
    let logging = Arc::new(Logging::new(
        run,
        pod_data.clone(),
        index,
        receiver,
        notices,
        WriterOptions::default(),
    )?);
    let (broker, client) = Broker::new();
    let broker = tokio::spawn(broker.run());
    let mut logger = client.subscriber().subscribe_logger();
    let (commands, rx) = mpsc::channel(4);
    let task = tokio::spawn(serve_commands(logging.clone(), rx, client, pod_data));
    assert!(!answer(&mut logger).await?);

    commands
        .send(LoggerCommand::Variables(vec!["LCU/speed".into()]))
        .await?;
    commands.send(LoggerCommand::Enable(true)).await?;
    assert!(answer(&mut logger).await?);
    let session = logging.status().session.ok_or("no session")?;
    input.send(data(SystemTime::now(), 3.0)).await?;

    commands.send(LoggerCommand::Enable(false)).await?;
    assert!(!answer(&mut logger).await?);
    // The front waits for an answer even when nothing changes.
    commands.send(LoggerCommand::Enable(false)).await?;
    assert!(!answer(&mut logger).await?);
    assert_eq!(
        fs::read_to_string(session.directory.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        1
    );
    assert!(!session.directory.join("data/LCU/unselected.csv").exists());

    // event stopping closes the writer, which ends the task and the broker.
    drop(input);
    timeout(WAIT, task).await??;
    timeout(WAIT, broker).await??;
    logging.shutdown().await?;
    Ok(())
}
