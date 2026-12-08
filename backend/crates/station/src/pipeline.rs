//! Transforms what `event` routes to the front into frontend WebSocket
//! payloads and publishes them through
//! [`crate::websocket::broker::BrokerClient`].
//!
//! It reads two queues: ⑥ ([`crate::event::ToPipeline`]: everything but
//! telemetry) and ⑨ (telemetry only, `Packet::Data` notifications).
//!
//! # Contract
//!
//! - **Immediate events.** Board connections, protections and board messages
//!   are published as soon as they arrive. Notices and order outcomes are
//!   published as messages from the backend itself (`backend/message`).
//! - **100 ms data aggregation.** `Packet::Data` frames are accumulated per
//!   packet ID in memory (cumulative `count`, mean `cycle_time` over the
//!   window, and per-measurement `last` + window `average`) and flushed to
//!   `podData/update` on a fixed interval.
//! - **Events before telemetry.** ⑥ is always read before ⑨, so a protection
//!   or a message never waits behind telemetry.
//! - **Saturation is `event`'s.** When ⑨ is full because `pipeline` is behind,
//!   `event` drops the front's copy of telemetry instead of waiting; `pipeline`
//!   itself drops nothing and awaits broker capacity.
//! - **Clean shutdown.** Once `event` has closed both queues, any pending
//!   telemetry is flushed to the broker before the task exits.
//!
//! # Not handled here
//!
//! - Frontend-to-backend topics (`order/send`, `logger/enable`,
//!   `logger/variables`, `connection/heartbeat`) are consumed by `websocket`,
//!   which also detects a lost frontend and reports it to `event` itself.
//! - `logger/response` is published directly by `logging`.
//! - `order/stateOrders` has no corresponding packet variant in
//!   `software_core::model::Packet` yet.

mod accumulator;
mod message;
mod timestamp;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::event::ToPipeline;
use crate::payload::{
    Connection, ConnectionUpdate, DataPacketUpdate, DataUpdate, ProtectionUpdate,
};
use crate::websocket::broker::BrokerClient;
use accumulator::DataAccumulator;
use software_core::model::{AdjId, BoardId, Packet, PodData};
use software_core::net::{Event, Notification};
use software_core::protocol::Index;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval_at};
use tracing::{debug, error, trace, warn};

/// Configuration for the pipeline task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// How often accumulated `Data` telemetry is flushed to the broker.
    pub data_flush_interval: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            data_flush_interval: Duration::from_millis(100),
        }
    }
}

/// Spawns the pipeline task consuming `rx` (⑥) and `data_rx` (⑨), both from
/// `event`, and publishing payloads to `broker`.
///
/// The task exits cleanly once both queues close and pending telemetry is
/// flushed, or immediately if `broker` has already shut down.
pub fn spawn(
    config: Config,
    rx: mpsc::Receiver<ToPipeline>,
    data_rx: mpsc::Receiver<Arc<Notification>>,
    broker: BrokerClient,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
) -> JoinHandle<()> {
    tokio::spawn(run_loop(config, rx, data_rx, broker, pod_data, index))
}

/// Runs the main pipeline loop, interleaving periodic 100 ms telemetry
/// flushes, incoming [`ToPipeline`] items and incoming telemetry.
async fn run_loop(
    config: Config,
    mut rx: mpsc::Receiver<ToPipeline>,
    mut data_rx: mpsc::Receiver<Arc<Notification>>,
    broker: BrokerClient,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
) {
    // `tokio::time::interval_at` panics on a zero duration; clamp to at least 1 ms.
    let period = config.data_flush_interval.max(Duration::from_millis(1));
    // Start the first tick after one full period rather than immediately at t = 0.
    let mut tick = interval_at(Instant::now() + period, period);
    // Skip missed ticks instead of firing a burst of catch-up flushes after a stall.
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let mut accumulator = DataAccumulator::default();

    // Track connection state for every board declared in the ADJ (all start disconnected).
    let mut board_connections: HashMap<BoardId, bool> =
        pod_data.boards.keys().map(|&id| (id, false)).collect();

    // Publish initial `false` states so the frontend immediately sees all boards.
    if !board_connections.is_empty()
        && !publish_or_log(
            broker
                .publish_connections(connection_snapshot(&board_connections, &pod_data))
                .await,
        )
    {
        return;
    }

    debug!(flush_interval = ?period, boards = board_connections.len(), "pipeline started");
    // Holds the latest snapshot per packet ID because `Broker::publish_data` replaces the whole map.
    let mut latest_data: HashMap<AdjId, DataPacketUpdate> = HashMap::new();

    // A closed queue answers "closed" instantly, every time, so it is no
    // longer polled: in a `biased;` select it would win every round.
    let mut events_open = true;
    let mut data_open = true;

    while events_open || data_open {
        // `biased;` polls branches in top-to-bottom order instead of randomly:
        // the flush tick first, so sustained traffic cannot starve flushes;
        // then events, so they never wait behind telemetry.
        tokio::select! {
            biased;
            // 1. Periodic 100 ms telemetry flush.
            _ = tick.tick() => {
                if !flush_data(&broker, &index, &mut accumulator, &mut latest_data).await {
                    return;
                }
            }
            // 2. Everything but telemetry (⑥).
            item = rx.recv(), if events_open => {
                let Some(item) = item else {
                    events_open = false;
                    continue;
                };
                if !handle_item(
                    item,
                    &broker,
                    &pod_data,
                    &index,
                    &mut accumulator,
                    &mut board_connections,
                )
                .await
                {
                    return;
                }
            }
            // 3. Telemetry (⑨): recording it never waits.
            notification = data_rx.recv(), if data_open => {
                let Some(notification) = notification else {
                    data_open = false;
                    continue;
                };
                if let Event::Received(Packet::Data(data)) = &notification.event {
                    accumulator.record(data, notification.at, &index);
                }
            }
        }
    }

    // `event` has closed both queues: publish what is left and stop.
    let _ = flush_data(&broker, &index, &mut accumulator, &mut latest_data).await;
    debug!("pipeline stopped: event closed both queues");
}

/// Handles a single [`ToPipeline`] item. Returns `false` if the broker closed.
async fn handle_item(
    item: ToPipeline,
    broker: &BrokerClient,
    pod_data: &PodData,
    index: &Index,
    accumulator: &mut DataAccumulator,
    board_connections: &mut HashMap<BoardId, bool>,
) -> bool {
    match item {
        ToPipeline::Received(notification) => {
            handle_notification(
                &notification,
                broker,
                pod_data,
                index,
                accumulator,
                board_connections,
            )
            .await
        }
        ToPipeline::Notice(notice) => match message::from_notice(notice, pod_data) {
            Some(message) => publish_or_log(broker.publish_backend_message(message).await),
            None => true,
        },
        ToPipeline::OrderSent { at, board, order } => {
            let message = message::from_order_sent(at, board, &order, pod_data, index);
            publish_or_log(broker.publish_backend_message(message).await)
        }
        ToPipeline::OrderFailed { at, order, reason } => {
            let message = message::from_order_failed(at, &order, &reason, pod_data, index);
            publish_or_log(broker.publish_backend_message(message).await)
        }
    }
}

/// Maps a wire-level [`Notification`] that arrived on ⑥ (connection
/// transition or decoded packet) to its WebSocket topic.
///
/// Returns `false` if publishing fails because the broker closed.
async fn handle_notification(
    notification: &Notification,
    broker: &BrokerClient,
    pod_data: &PodData,
    index: &Index,
    accumulator: &mut DataAccumulator,
    board_connections: &mut HashMap<BoardId, bool>,
) -> bool {
    match &notification.event {
        Event::Connected | Event::Disconnected => {
            let is_connected = matches!(notification.event, Event::Connected);
            if board_connections.insert(notification.board, is_connected) == Some(is_connected) {
                return true;
            }
            debug!(board = ?notification.board, connected = is_connected,
                "board connection change published");
            let snapshot = connection_snapshot(board_connections, pod_data);
            publish_or_log(broker.publish_connections(snapshot).await)
        }
        // `event` sends telemetry on ⑨; recorded all the same if it ever
        // arrives here.
        Event::Received(Packet::Data(data)) => {
            accumulator.record(data, notification.at, index);
            true
        }
        Event::Received(Packet::Protection(protection)) => {
            let update = ProtectionUpdate {
                id: protection.id,
                value: protection.value.clone(),
                timestamp: timestamp::from_short(notification.at, protection.timestamp),
            };
            publish_or_log(broker.publish_protection(update).await)
        }
        Event::Received(Packet::Message(msg)) => {
            let update = message::from_board_message(
                notification.board,
                notification.at,
                msg,
                pod_data,
                index,
            );
            publish_or_log(broker.publish_message(update).await)
        }
        Event::Received(Packet::Order(order)) => {
            warn!(id = order.id.0, "ignoring unexpected inbound order packet");
            true
        }
    }
}

/// Drains all telemetry packets updated during the current window and
/// publishes each [`crate::payload::DataPacketUpdate`] to the broker.
///
/// Stops early and returns `false` if the broker has closed.
async fn flush_data(
    broker: &BrokerClient,
    index: &Index,
    accumulator: &mut DataAccumulator,
    latest_data: &mut HashMap<AdjId, DataPacketUpdate>,
) -> bool {
    let updates = accumulator.drain_updates(index);
    if updates.is_empty() {
        return true;
    }
    trace!(
        updated = updates.len(),
        packets = latest_data.len(),
        "telemetry window flushed"
    );
    for update in updates {
        latest_data.insert(update.id, update);
    }
    publish_or_log(broker.publish_data(DataUpdate(latest_data.clone())).await)
}

/// Converts a broker publish result into a loop-continuation flag (`true` to
/// keep running, `false` to exit), logging an error when the broker closes.
fn publish_or_log(result: Result<(), crate::websocket::broker::Error>) -> bool {
    match result {
        Ok(()) => true,
        Err(err) => {
            error!(%err, "websocket broker closed, stopping pipeline");
            false
        }
    }
}

/// Builds the full `connection/update` snapshot from `board_connections`.
fn connection_snapshot(
    board_connections: &HashMap<BoardId, bool>,
    pod_data: &PodData,
) -> ConnectionUpdate {
    ConnectionUpdate(
        board_connections
            .iter()
            .map(|(&id, &is_connected)| {
                let name = message::board_name(pod_data, id);
                (name.clone(), Connection { name, is_connected })
            })
            .collect(),
    )
}
