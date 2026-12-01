//! Transforms [`crate::event::ToPipeline`] items into frontend WebSocket payloads
//! and publishes them through [`crate::websocket::broker::BrokerClient`].
//!
//! # Contract
//!
//! - **Immediate events.** Connections, protections, board messages, backend
//!   problems, and order outcomes are converted and published immediately.
//! - **100 ms data aggregation.** `Packet::Data` frames are accumulated per
//!   packet ID in memory (cumulative `count`, mean `cycle_time` over the
//!   window, and per-measurement `last` + window `average`) and flushed to
//!   `podData/update` on a fixed interval. Idle packets are not republished.
//! - **Wait, don't drop.** Reads continuously from `channels.pipeline` and
//!   awaits broker capacity instead of dropping decoded events.
//! - **Clean shutdown.** When `event` closes the input channel (`None`), any
//!   pending telemetry is flushed to the broker before the task exits.
//! - **No error policy.** `event` already decides what is silent, shown, or
//!   fatal; `pipeline` only formats and publishes.
//!
//! # Topics not handled here
//!
//! - Frontend-to-backend topics (`order/send`, `logger/enable`,
//!   `logger/variables`, `connection/heartbeat`) are consumed by `websocket`.
//! - `logger/response` is published directly by `logging`.
//! - `order/stateOrders` has no corresponding packet variant in
//!   `software_core::model::Packet` yet.

mod accumulator;
mod message;
mod timestamp;

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use accumulator::DataAccumulator;
use crate::event::ToPipeline;
use crate::payload::{Connection, ProtectionUpdate};
use crate::websocket::broker::BrokerClient;
use software_core::model::{Packet, PodData};
use software_core::net::{Event, Notification};
use software_core::protocol::Index;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval_at};
use tracing::{error, warn};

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

/// Spawns the pipeline task consuming `rx` and publishing to `broker`.
///
/// The task exits cleanly once `rx` closes and pending telemetry is flushed,
/// or immediately if `broker` has already shut down.
pub fn spawn(
    config: Config,
    rx: mpsc::Receiver<ToPipeline>,
    broker: BrokerClient,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
) -> JoinHandle<()> {
    tokio::spawn(run_loop(config, rx, broker, pod_data, index))
}

/// Runs the main pipeline event loop, interleaving incoming `ToPipeline`
/// events with periodic flushes of accumulated telemetry.
///
/// Exits cleanly once `rx` closes (after a final telemetry flush) or
/// immediately if the WebSocket broker shuts down.
async fn run_loop(
    config: Config,
    mut rx: mpsc::Receiver<ToPipeline>,
    broker: BrokerClient,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
) {
    // `tokio::time::interval_at` panics on a zero duration; clamp to at least 1 ms.
    let period = config.data_flush_interval.max(Duration::from_millis(1));
    // Start the first tick after one full period rather than immediately at t = 0.
    let mut tick = interval_at(Instant::now() + period, period);
    // If the runtime stalls, skip missed ticks instead of firing a burst of catch-up flushes.
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let mut accumulator = DataAccumulator::default();

    loop {
        // `biased;` polls branches in top-to-bottom order instead of randomly.
        // Checking the flush tick first guarantees sustained high-rate UDP traffic
        // cannot starve the 100 ms telemetry publication.
        tokio::select! {
            biased;
            _ = tick.tick() => {
                if !flush_data(&broker, &index, &mut accumulator).await {
                    return;
                }
            }
            item = rx.recv() => {
                match item {
                    Some(msg) => {
                        if !handle_item(msg, &broker, &pod_data, &index, &mut accumulator).await {
                            return;
                        }
                    }
                    None => {
                        // Upstream (`event`) closed: perform a best-effort flush of any
                        // buffered telemetry before exiting.
                        let _ = flush_data(&broker, &index, &mut accumulator).await;
                        return;
                    }
                }
            }
        }
    }
}

/// Handles a single [`ToPipeline`] item. Returns `false` if the broker closed.
async fn handle_item(
    item: ToPipeline,
    broker: &BrokerClient,
    pod_data: &PodData,
    index: &Index,
    accumulator: &mut DataAccumulator,
) -> bool {
    match item {
        ToPipeline::Received(notification) => {
            handle_notification(&notification, broker, pod_data, index, accumulator).await
        }
        ToPipeline::Problem(problem) => match message::from_problem(problem, pod_data) {
            Some(update) => publish_or_log(broker.publish_message(update).await),
            None => true,
        },
        ToPipeline::OrderSent { at, board, order } => {
            let update = message::from_order_sent(at, board, order, pod_data);
            publish_or_log(broker.publish_message(update).await)
        }
        ToPipeline::OrderFailed { at, order, reason } => {
            let update = message::from_order_failed(at, order, reason, pod_data, index);
            publish_or_log(broker.publish_message(update).await)
        }
    }
}

/// Maps a wire-level [`Notification`] (connection state change or decoded
/// packet) to its corresponding WebSocket topic or telemetry accumulator.
///
/// Returns `false` if publishing fails because the broker closed.
async fn handle_notification(
    notification: &Notification,
    broker: &BrokerClient,
    pod_data: &PodData,
    index: &Index,
    accumulator: &mut DataAccumulator,
) -> bool {
    match &notification.event {
        Event::Connected => {
            let update = Connection {
                name: message::board_name(pod_data, notification.board),
                is_connected: true,
            };
            publish_or_log(broker.publish_connection(update).await)
        }
        Event::Disconnected => {
            let update = Connection {
                name: message::board_name(pod_data, notification.board),
                is_connected: false,
            };
            publish_or_log(broker.publish_connection(update).await)
        }
        Event::Received(Packet::Data(data)) => {
            accumulator.record(data, notification.at, index);
            true
        }
        Event::Received(Packet::Protection(protection)) => {
            let update = ProtectionUpdate::from(protection.clone());
            publish_or_log(broker.publish_protection(update).await)
        }
        Event::Received(Packet::Message(msg)) => {
            let update =
                message::from_board_message(notification.board, notification.at, msg, pod_data, index);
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
) -> bool {
    for update in accumulator.drain_updates(index) {
        if !publish_or_log(broker.publish_data(update).await) {
            return false;
        }
    }
    true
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