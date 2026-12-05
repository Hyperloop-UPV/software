//! Transforms [`crate::event::ToPipeline`] items into frontend WebSocket payloads,
//! publishes them through [`crate::websocket::broker::BrokerClient`], and monitors
//! the `websocket ↔ front` connection state.
//!
//! # Contract
//!
//! - **Immediate events.** Connections, protections, board messages, backend
//!   problems, and order outcomes are converted and published immediately.
//! - **100 ms data aggregation.** `Packet::Data` frames are accumulated per
//!   packet ID in memory (cumulative `count`, mean `cycle_time` over the
//!   window, and per-measurement `last` + window `average`) and flushed to
//!   `podData/update` on a fixed interval. Idle packets are not republished.
//! - **Frontend connection watchdog.** Tracks active frontend sessions reported
//!   by `websocket`. Losing the last frontend starts a reconnect grace period
//!   (default 3 s); a heartbeat timeout on the last client or expiration of
//!   that grace period sends a [`ProblemKind::Fatal`] to `event`.
//! - **Wait, don't drop.** Reads continuously from `channels.pipeline` and
//!   awaits broker capacity instead of dropping decoded events.
//! - **Clean shutdown.** When `event` closes the input channel (`None`), any
//!   pending telemetry is flushed to the broker before the task exits.
//!
//! # Topics not handled here
//!
//! - Frontend-to-backend topics (`order/send`, `logger/enable`,
//!   `logger/variables`, `connection/heartbeat`) are consumed by `websocket`.
//! - `logger/response` is published directly by `logging`.
//! - `order/stateOrders` has no corresponding packet variant in
//!   `software_core::model::Packet` yet.

mod accumulator;
mod frontend;
mod message;
mod timestamp;

#[cfg(test)]
mod tests;

pub use frontend::FrontendEvent;
use std::collections::HashMap;

use std::sync::Arc;
use std::time::Duration;

use crate::event::{Problem, ProblemKind, ToPipeline};
use crate::payload::{Connection, ProtectionUpdate, ConnectionUpdate, DataPacketUpdate, DataUpdate};
use crate::websocket::broker::BrokerClient;
use accumulator::DataAccumulator;
use frontend::FrontendWatchdog;
use software_core::model::{BoardId, Packet, PodData, AdjId};
use software_core::net::{Event, Notification};
use software_core::protocol::Index;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep_until};
use tracing::{error, info, warn};

/// Configuration for the pipeline task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// How often accumulated `Data` telemetry is flushed to the broker.
    pub data_flush_interval: Duration,
    /// Maximum time allowed between `connection/heartbeat` keep-alives for a
    /// frontend session before it is considered dead.
    pub frontend_heartbeat_timeout: Duration,
    /// Grace period allowed for a frontend client to reconnect after the last
    /// active frontend socket closes before reporting a fatal problem to `event`.
    pub frontend_disconnect_timeout: Duration,
    /// Queue fill percentage (1–100) at which `pipeline` pauses UDP `Data` updates.
    pub saturation_high_percent: u8,
    /// Queue fill percentage (0–100) at or below which `pipeline` resumes UDP `Data` updates.
    pub saturation_low_percent: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            data_flush_interval: Duration::from_millis(100),
            frontend_heartbeat_timeout: Duration::from_secs(3),
            frontend_disconnect_timeout: Duration::from_secs(3),
            saturation_high_percent: 80,
            saturation_low_percent: 25,
        }
    }
}

/// Spawns the pipeline task consuming `rx` (`event`) and `frontend_rx`
/// (`websocket`), publishing payloads to `broker`, and reporting frontend
/// disconnects on `problems`.
///
/// The task exits cleanly once `rx` closes and pending telemetry is flushed,
/// or immediately if `broker` has already shut down.
pub fn spawn(
    config: Config,
    rx: mpsc::Receiver<ToPipeline>,
    frontend_rx: mpsc::Receiver<FrontendEvent>,
    problems: mpsc::Sender<Problem>,
    broker: BrokerClient,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
) -> JoinHandle<()> {
    tokio::spawn(run_loop(
        config,
        rx,
        frontend_rx,
        problems,
        broker,
        pod_data,
        index,
    ))
}

/// Runs the main pipeline event loop, interleaving frontend connection checks,
/// periodic 100 ms telemetry flushes, and incoming [`ToPipeline`] events.
async fn run_loop(
    config: Config,
    mut rx: mpsc::Receiver<ToPipeline>,
    mut frontend_rx: mpsc::Receiver<FrontendEvent>,
    problems: mpsc::Sender<Problem>,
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
    let mut watchdog = FrontendWatchdog::new(
        config.frontend_heartbeat_timeout,
        config.frontend_disconnect_timeout,
    );
    let mut saturation = SaturationState::new(
        rx.max_capacity(),
        config.saturation_high_percent,
        config.saturation_low_percent,
    );
    let mut frontend_open = true;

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

    // Holds the latest snapshot per packet ID because `Broker::publish_data` replaces the whole map.
    let mut latest_data: HashMap<AdjId, DataPacketUpdate> = HashMap::new();

    loop {
        let frontend_deadline = watchdog.deadline();

        // `biased;` polls branches in top-to-bottom order instead of randomly.
        // Checking frontend liveness and the 100 ms flush tick first prevents
        // sustained high-rate UDP traffic from starving disconnects or flushes.
        tokio::select! {
            biased;
            // 1. Frontend reconnect grace timer expired (only polled while a deadline is active).
            _ = async {
                if let Some(deadline) = frontend_deadline {
                    sleep_until(deadline).await;
                }
            }, if frontend_deadline.is_some() => {
                if let Some(reason) = watchdog.on_timeout(Instant::now()) {
                    report_frontend_fatal(&problems, reason).await;
                }
            }
            // 2. Frontend session lifecycle events forwarded from `websocket`.
            fe = frontend_rx.recv(), if frontend_open => {
                match fe {
                    Some(event) => {
                        if let Some(reason) = watchdog.on_event(event, Instant::now()) {
                            report_frontend_fatal(&problems, reason).await;
                        }
                    }
                    None => {
                        // Stop polling once `websocket` drops its sender so a closed
                        // channel does not win every `biased;` round.
                        frontend_open = false;
                    }
                }
            }
            // 3. Periodic 100 ms telemetry flush (skipped while saturated).
            _ = tick.tick() => {
                if !saturation.is_saturated()
                    && !flush_data(&broker, &index, &mut accumulator, &mut latest_data).await
                {
                    return;
                }
            }
            // 4. Incoming routed items from `event`.
            item = rx.recv() => {
                match item {
                    Some(msg) => {
                        saturation.observe(rx.len());
                        if saturation.is_saturated() && is_udp_data(&msg) {
                            saturation.record_drop();
                            continue;
                        }
                        if !handle_item(
                            msg,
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
                    None => {
                        let _ = flush_data(&broker, &index, &mut accumulator, &mut latest_data).await;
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
        // TODO(websocket-merge): If `websocket` / `payload` splits backend problem onto a dedicated `problem/update` topic.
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

/// Maps a wire-level [`Notification`] (connection transition or decoded packet)
/// to its WebSocket topic or the 100 ms telemetry accumulator.
///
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
            let snapshot = connection_snapshot(board_connections, pod_data);
            publish_or_log(broker.publish_connections(snapshot).await)
        }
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

/// Reports a fatal frontend-disconnect [`Problem`] to `event` so it propagates
/// the pod fault and performs an ordered shutdown.
async fn report_frontend_fatal(problems: &mpsc::Sender<Problem>, reason: &'static str) {
    error!(
        reason,
        "frontend connection lost, reporting fatal problem to event"
    );
    let problem = Problem::now(ProblemKind::Fatal, None, reason);
    if problems.send(problem).await.is_err() {
        warn!("event problems channel closed before frontend disconnect could be reported");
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

/// Returns `true` for high-rate UDP telemetry frames that can be shed while saturated.
fn is_udp_data(item: &ToPipeline) -> bool {
    matches!(
        item,
        ToPipeline::Received(notification)
            if matches!(notification.event, Event::Received(Packet::Data(_)))
    )
}

/// Tracks channel-backlog saturation with hysteresis so `pipeline` pauses UDP
/// `Data` updates under heavy load without dropping discrete events.
struct SaturationState {
    high_water: usize,
    low_water: usize,
    saturated: bool,
    dropped_data: u64,
}

impl SaturationState {
    fn new(capacity: usize, high_percent: u8, low_percent: u8) -> Self {
        let high_pct = usize::from(high_percent.clamp(1, 100));
        let low_pct = usize::from(low_percent.min(high_percent));
        let high_water = (capacity * high_pct).div_ceil(100).max(1);
        let low_water = ((capacity * low_pct) / 100).min(high_water.saturating_sub(1));
        Self {
            high_water,
            low_water,
            saturated: false,
            dropped_data: 0,
        }
    }

    fn is_saturated(&self) -> bool {
        self.saturated
    }

    /// Updates saturation state using `queued_after_recv` (items still waiting
    /// in `rx` immediately after popping one item).
    fn observe(&mut self, queued_after_recv: usize) {
        let depth = queued_after_recv.saturating_add(1);
        if !self.saturated && depth >= self.high_water {
            self.saturated = true;
            self.dropped_data = 0;
            warn!(
                queued = depth,
                high_water = self.high_water,
                "pipeline saturated; pausing UDP data updates"
            );
        } else if self.saturated && queued_after_recv <= self.low_water {
            self.saturated = false;
            info!(
                queued = queued_after_recv,
                low_water = self.low_water,
                dropped_data = self.dropped_data,
                "pipeline unsaturated; resuming UDP data updates"
            );
            self.dropped_data = 0;
        }
    }

    fn record_drop(&mut self) {
        self.dropped_data = self.dropped_data.saturating_add(1);
    }
}
