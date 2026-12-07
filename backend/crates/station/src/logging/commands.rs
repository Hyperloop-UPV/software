//! Turns the frontend's logger commands into recording sessions.
//!
//! `websocket` queues `logger/variables` and `logger/enable` as
//! [`LoggerCommand`]s. This task applies them to [`Logging`] and answers on
//! `logger/response` with the actual recording state:
//!
//! - `logger/variables` replaces the selection for the next start, as
//!   `"<board>/<measurement alias>"` entries. A session that is already
//!   recording keeps its own. Unknown entries are skipped with a warning.
//! - Until a selection arrives, a start records every data measurement of
//!   every board: competition-view only sends `logger/enable`.
//! - Every `logger/enable` is answered, even when nothing changes, because
//!   the frontend waits for the answer.
//! - A session that ends on its own (a write error) is answered with `false`
//!   too; the reason reaches the front as a notice from the writer.
//!
//! Protection files are prepared for every board, whatever the selection.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use software_core::model::{BoardId, PacketType, PodData};
use tokio::sync::mpsc;

use crate::{
    payload::LoggerResponse,
    websocket::{LoggerCommand, broker::BrokerClient},
};

use super::{Logging, MeasurementKey, Phase, SessionSelection};

/// Every recordable measurement, by its `"<board>/<alias>"` name.
#[derive(Debug)]
struct Names {
    keys: HashMap<String, MeasurementKey>,
    /// Every name, sorted: the selection until the front sends one.
    all: Vec<String>,
    boards: Vec<BoardId>,
}

impl Names {
    fn new(pod_data: &PodData) -> Self {
        let mut keys = HashMap::new();
        for board in pod_data.boards.values() {
            for packet in board.packets.values() {
                if let PacketType::Data(measurements) = &packet.packet_type {
                    for measurement in measurements {
                        keys.insert(
                            format!("{}/{}", board.name, measurement.alias),
                            MeasurementKey {
                                board: board.id,
                                measurement_id: measurement.id,
                            },
                        );
                    }
                }
            }
        }
        let mut all: Vec<String> = keys.keys().cloned().collect();
        all.sort();
        Self {
            keys,
            all,
            boards: pod_data.boards.keys().copied().collect(),
        }
    }

    /// The session for `requested`, or for every measurement if the front
    /// has not sent a selection yet.
    fn selection(&self, requested: Option<&[String]>) -> SessionSelection {
        let requested = requested.unwrap_or(&self.all);
        let mut seen = HashSet::new();
        let mut measurements = Vec::new();
        let mut accepted = Vec::new();
        for name in requested {
            match self.keys.get(name) {
                Some(&key) if seen.insert(key) => {
                    measurements.push(key);
                    accepted.push(name.clone());
                }
                Some(_) => {}
                None => tracing::warn!(%name, "unknown logger variable skipped"),
            }
        }
        SessionSelection {
            measurements,
            connected_boards: self.boards.clone(),
            selected_variables: serde_json::Value::from(accepted),
        }
    }
}

/// Applies the frontend's logger commands until `websocket` drops its end of
/// `commands` or the writer closes.
///
/// It holds a [`BrokerClient`], so it must end for the broker to stop: when
/// `event` stops, the writer closes and this task ends with it.
pub async fn serve_commands(
    logging: Arc<Logging>,
    mut commands: mpsc::Receiver<LoggerCommand>,
    broker: BrokerClient,
    pod_data: Arc<PodData>,
) {
    let names = Names::new(&pod_data);
    let mut requested: Option<Vec<String>> = None;
    let mut status = logging.subscribe();
    let mut recording = false;
    if broker.publish_logger(LoggerResponse(false)).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { break };
                match command {
                    LoggerCommand::Variables(list) => {
                        tracing::debug!(variables = list.len(), "logger selection received from the front");
                        requested = Some(list);
                        continue;
                    }
                    LoggerCommand::Enable(true) => {
                        let selection = names.selection(requested.as_deref());
                        tracing::debug!(measurements = selection.measurements.len(),
                            all = requested.is_none(), "logger start requested by the front");
                        if let Err(error) = logging.play(selection).await {
                            tracing::warn!(%error, "logger start from the front failed");
                        }
                    }
                    LoggerCommand::Enable(false) => {
                        tracing::debug!("logger stop requested by the front");
                        if let Err(error) = logging.stop().await {
                            tracing::warn!(%error, "logger stop from the front reported errors");
                        }
                    }
                }
                recording = logging.status().phase == Phase::Recording;
                if broker.publish_logger(LoggerResponse(recording)).await.is_err() {
                    break;
                }
            }
            changed = status.changed() => {
                let Ok(status) = changed else { break };
                // Starting and Stopping keep the previous answer.
                if matches!(status.phase, Phase::Recording | Phase::Inactive | Phase::Closed) {
                    let now = status.phase == Phase::Recording;
                    if now != recording {
                        recording = now;
                        if broker.publish_logger(LoggerResponse(recording)).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
