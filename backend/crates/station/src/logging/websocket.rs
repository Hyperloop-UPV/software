//! Logging test-runner adapter for the existing WebSocket command contract.
//! No selection means all telemetry; an explicit empty list selects none.
//! Changes apply to the next session. Invalid selections block the next start
//! until corrected, so a failed selection never silently starts logging all data.

use super::{Logging, MeasurementKey, Phase, SessionSelection};
use crate::{
    payload::{BackendMessage, LoggerResponse, MessageTimestamp},
    websocket::{Commands, LoggerCommand, OrderForwarder, broker::BrokerClient},
};
use software_core::{
    adj::Adj,
    model::{MessageLevel, OrderPacket, PacketType},
    protocol::Index,
};
use std::{collections::HashSet, sync::Arc};
use tokio::{sync::mpsc, task::JoinHandle};

/// Wire both existing command destinations and start the logging controller.
pub fn spawn_controls(
    logger: Arc<Logging>,
    adj: Arc<Adj>,
    index: Arc<Index>,
    orders: mpsc::Sender<OrderPacket>,
    broker: BrokerClient,
    mut disconnected: mpsc::Receiver<()>,
) -> (Commands, JoinHandle<()>) {
    let (sender, mut commands) = mpsc::channel(32);
    let destinations = Commands {
        orders: Some(OrderForwarder::new(index, orders)),
        logger: Some(sender),
    };
    let task = tokio::spawn(async move {
        let mut selection = resolve_selection(&adj, None);
        let mut updates = logger.subscribe();
        let mut previous_error = None;
        let mut previous_phase = None;
        let mut applied = logger.status().phase == Phase::Recording;
        if broker
            .publish_logger(LoggerResponse(applied))
            .await
            .is_err()
        {
            return;
        }
        loop {
            let mut acknowledge = false;
            tokio::select! {
                biased;
                Some(()) = disconnected.recv() => {
                    acknowledge = true;
                    if let Err(error) = logger.emergency_stop().await {
                        publish_notice(&broker, MessageLevel::Fault, format!("Emergency stop failed: {error}")).await;
                    }
                }
                command = commands.recv() => match command {
                    Some(LoggerCommand::Variables(variables)) => {
                        selection = resolve_selection(&adj, Some(&variables));
                        if let Err(error) = &selection {
                            publish_notice(&broker, MessageLevel::Warning, error.clone()).await;
                        }
                    }
                    Some(LoggerCommand::Enable(enable)) => {
                        acknowledge = true;
                        let result = if enable {
                            match &selection {
                                Ok(selection) => logger.play(selection.clone()).await.map(|_| ()).map_err(|e| e.to_string()),
                                Err(error) => Err(format!("Cannot start logging: {error}")),
                            }
                        } else { logger.stop().await.map(|_| ()).map_err(|e| e.to_string()) };
                        if let Err(error) = result { publish_notice(&broker, MessageLevel::Fault, error).await; }
                    }
                    None => break,
                },
                change = updates.changed() => {
                    if change.is_err() {
                        let _ = broker.publish_logger(LoggerResponse(false)).await;
                        break;
                    }
                }
            }
            let status = logger.status();
            // Publish the applied state, including repeated commands, only after
            // play/stop has completed its file preparation or flush/close.
            let recording = match status.phase {
                Phase::Recording => true,
                Phase::Inactive | Phase::Closed => false,
                Phase::Starting | Phase::Stopping => applied,
            };
            if acknowledge || recording != applied {
                if broker
                    .publish_logger(LoggerResponse(recording))
                    .await
                    .is_err()
                {
                    break;
                }
                applied = recording;
            }
            if status.last_error != previous_error {
                if let Some(error) = &status.last_error {
                    publish_notice(&broker, MessageLevel::Fault, error.clone()).await;
                }
                previous_error = status.last_error.clone();
            }
            if previous_phase != Some(status.phase) {
                let session = status
                    .session
                    .as_ref()
                    .map(|s| s.directory.display().to_string())
                    .or_else(|| {
                        status
                            .last_stop
                            .as_ref()
                            .map(|s| s.session.directory.display().to_string())
                    });
                publish_notice(
                    &broker,
                    MessageLevel::Info,
                    format!(
                        "Logging {:?}{}",
                        status.phase,
                        session
                            .map(|path| format!("; directory={path}"))
                            .unwrap_or_default()
                    ),
                )
                .await;
                previous_phase = Some(status.phase);
            }
            if status.phase == Phase::Closed {
                break;
            }
        }
    });
    (destinations, task)
}

/// Feedback uses the existing backend/message topic, not a new order-ACK topic.
pub async fn publish_notice(broker: &BrokerClient, kind: MessageLevel, text: String) {
    let date = jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC);
    let _ = broker
        .publish_backend_message(BackendMessage {
            kind,
            board: None,
            text,
            timestamp: MessageTimestamp {
                year: date.year() as u16,
                month: date.month() as u8,
                day: date.day() as u8,
                hour: date.hour() as u8,
                minute: date.minute() as u8,
                second: date.second() as u8,
            },
        })
        .await;
}

fn resolve_selection(adj: &Adj, requested: Option<&[String]>) -> Result<SessionSelection, String> {
    let mut boards: Vec<_> = adj.pod_data.boards.values().collect();
    boards.sort_by_key(|board| board.id.0);
    let mut fields = Vec::new();
    for board in &boards {
        for packet in board.packets.values() {
            if let PacketType::Data(measurements) = &packet.packet_type {
                fields.extend(measurements.iter().map(|field| (*board, field)));
            }
        }
    }
    let mut selected = Vec::new();
    if let Some(requested) = requested {
        for name in requested {
            let (board, token) = name
                .split_once('/')
                .ok_or_else(|| format!("Invalid variable {name:?}; use board/id or board/alias"))?;
            let mut matching = fields.iter().filter(|(b, m)| {
                b.name == board && (m.id.0.to_string() == token || m.alias == token)
            });
            let found = matching
                .next()
                .ok_or_else(|| format!("Unknown telemetry variable {name:?}"))?;
            if matching.any(|(b, m)| b.id != found.0.id || m.id != found.1.id) {
                return Err(format!("Ambiguous telemetry variable {name:?}"));
            }
            selected.push(*found);
        }
    } else {
        selected.extend(fields);
    }
    selected.sort_by_key(|(board, field)| (board.id.0, field.id.0));
    let mut seen = HashSet::new();
    selected.retain(|(board, field)| seen.insert((board.id, field.id)));
    Ok(SessionSelection {
        measurements: selected
            .iter()
            .map(|(board, field)| MeasurementKey {
                board: board.id,
                measurement_id: field.id,
            })
            .collect(),
        connected_boards: boards.iter().map(|b| b.id).collect(),
        selected_variables: serde_json::json!(
            selected
                .iter()
                .map(|(board, field)| format!("{}/{}", board.name, field.id.0))
                .collect::<Vec<_>>()
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logging::test_support::*;

    #[test]
    fn selections_resolve_numeric_ids_and_aliases_without_order_parameters() -> TestResult {
        let (adj, _) = definitions();
        let names = vec!["LCU/3000".into(), "LCU/speed".into()];
        let selected = resolve_selection(&adj, Some(&names))?;
        assert_eq!(
            selected.measurements,
            vec![MeasurementKey {
                board: LCU,
                measurement_id: SPEED
            }]
        );
        assert_eq!(selected.selected_variables, serde_json::json!(["LCU/3000"]));
        assert!(resolve_selection(&adj, Some(&["LCU/enabled_command".into()])).is_err());
        assert!(resolve_selection(&adj, Some(&["speed".into()])).is_err());
        assert!(resolve_selection(&adj, Some(&["Unknown/3000".into()])).is_err());
        Ok(())
    }

    #[test]
    fn omitted_selection_and_empty_selection_have_distinct_meanings() -> TestResult {
        let (adj, _) = definitions();
        assert_eq!(resolve_selection(&adj, None)?.measurements.len(), 2);
        assert!(resolve_selection(&adj, Some(&[]))?.measurements.is_empty());
        assert_eq!(
            resolve_selection(&adj, Some(&[]))?.connected_boards.len(),
            2
        );
        Ok(())
    }
}
