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

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::event::{Problem, ProblemKind, ToPipeline};
use crate::payload::{
    Connection, DataPacketUpdate, MeasurementUpdate, MessageKind, MessagePayload,
    MessageTimestamp, MessageUpdate, ProtectionUpdate,
};
use crate::websocket::broker::BrokerClient;
use software_core::model::{
    AdjId, BoardId, DataPacket, MessagePacket, OrderPacket, Packet, PacketType, PodData,
    ShortTimestamp, Value,
};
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

async fn run_loop(
    config: Config,
    mut rx: mpsc::Receiver<ToPipeline>,
    broker: BrokerClient,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
) {
    let period = config.data_flush_interval.max(Duration::from_millis(1));
    let mut tick = interval_at(Instant::now() + period, period);
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let mut accumulator = DataAccumulator::default();

    loop {
        // Poll the 100 ms flush tick first so sustained high-rate UDP traffic
        // can never starve telemetry publication.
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
        ToPipeline::Problem(problem) => handle_problem(problem, broker, pod_data).await,
        ToPipeline::OrderSent { at, board, order } => {
            handle_order_sent(at, board, order, broker, pod_data).await
        }
        ToPipeline::OrderFailed { at, order, reason } => {
            handle_order_failed(at, order, reason, broker, pod_data, index).await
        }
    }
}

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
                name: board_name(pod_data, notification.board),
                is_connected: true,
            };
            publish_or_log(broker.publish_connection(update).await)
        }
        Event::Disconnected => {
            let update = Connection {
                name: board_name(pod_data, notification.board),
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
        Event::Received(Packet::Message(message)) => {
            let update = build_board_message(notification.board, notification.at, message, pod_data, index);
            publish_or_log(broker.publish_message(update).await)
        }
        Event::Received(Packet::Order(order)) => {
            warn!(id = order.id.0, "ignoring unexpected inbound order packet");
            true
        }
    }
}

async fn handle_problem(problem: Problem, broker: &BrokerClient, pod_data: &PodData) -> bool {
    let kind = match problem.kind {
        ProblemKind::Shown => MessageKind::Warning,
        ProblemKind::Fatal => MessageKind::Fault,
        ProblemKind::Silent => return true,
    };

    let board = problem
        .board
        .map_or_else(|| "backend".to_string(), |id| board_name(pod_data, id));

    let update = MessageUpdate {
        kind,
        payload: MessagePayload::Text(problem.text),
        board,
        name: "backend".to_string(),
        timestamp: timestamp_from_system_time(problem.at),
    };

    publish_or_log(broker.publish_message(update).await)
}

async fn handle_order_sent(
    at: SystemTime,
    board: Option<BoardId>,
    order: OrderPacket,
    broker: &BrokerClient,
    pod_data: &PodData,
) -> bool {
    let board_label = board.map_or_else(|| "all".to_string(), |id| board_name(pod_data, id));

    let update = MessageUpdate {
        kind: MessageKind::Info,
        payload: MessagePayload::Text(format!("Order {} sent", order.id.0)),
        board: board_label,
        name: order.id.0.to_string(),
        timestamp: timestamp_from_system_time(at),
    };

    publish_or_log(broker.publish_message(update).await)
}

async fn handle_order_failed(
    at: SystemTime,
    order: OrderPacket,
    reason: String,
    broker: &BrokerClient,
    pod_data: &PodData,
    index: &Index,
) -> bool {
    let board_label = if order.id == AdjId(0) {
        "all".to_string()
    } else if let Some(def) = index.packet(order.id) {
        board_name(pod_data, def.board)
    } else {
        "backend".to_string()
    };

    let update = MessageUpdate {
        kind: MessageKind::Warning,
        payload: MessagePayload::Text(reason),
        board: board_label,
        name: order.id.0.to_string(),
        timestamp: timestamp_from_system_time(at),
    };

    publish_or_log(broker.publish_message(update).await)
}

fn build_board_message(
    board: BoardId,
    at: SystemTime,
    message: &MessagePacket,
    pod_data: &PodData,
    index: &Index,
) -> MessageUpdate {
    let kind = match index.packet(message.id) {
        Some(def) => match def.packet_type {
            PacketType::Message(level) => MessageKind::from(level),
            _ => {
                warn!(id = message.id.0, "message packet id does not map to PacketType::Message");
                MessageKind::Info
            }
        },
        None => {
            warn!(id = message.id.0, "unknown message packet id in index");
            MessageKind::Info
        }
    };

    let name = if message.origin.is_empty() {
        message.id.0.to_string()
    } else {
        message.origin.clone()
    };

    MessageUpdate {
        kind,
        payload: MessagePayload::Text(message.message.clone()),
        board: board_name(pod_data, board),
        name,
        timestamp: timestamp_from_short(at, message.timestamp),
    }
}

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

fn publish_or_log(result: Result<(), crate::websocket::broker::Error>) -> bool {
    match result {
        Ok(()) => true,
        Err(err) => {
            error!(%err, "websocket broker closed, stopping pipeline");
            false
        }
    }
}

fn board_name(pod_data: &PodData, board: BoardId) -> String {
    pod_data
        .boards
        .get(&board)
        .map_or_else(|| format!("board-{}", board.0), |b| b.name.clone())
}

// ---------------------------------------------------------------------------
// 100 ms Telemetry Accumulator
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct DataAccumulator {
    packets: HashMap<AdjId, PacketWindow>,
}

#[derive(Debug)]
struct PacketWindow {
    /// Total packets received for this ID since startup.
    count: u64,
    /// Arrival timestamp of the previous packet (persists across flush windows).
    last_at: Option<SystemTime>,
    /// Last computed mean cycle time in nanoseconds.
    last_cycle_time_ns: u64,
    /// Sum of inter-arrival deltas (ns) within the current window.
    cycle_sum_ns: u128,
    /// Number of inter-arrival deltas recorded within the current window.
    cycle_samples: u64,
    /// Positional measurement accumulators matching `PacketType::Data`.
    measurements: Vec<Option<MeasurementAccumulator>>,
    /// Whether at least one packet arrived since the last flush.
    dirty: bool,
}

#[derive(Debug)]
enum MeasurementAccumulator {
    Numeric { last: f64, sum: f64, samples: u64 },
    Boolean(bool),
    Enum(String),
}

impl MeasurementAccumulator {
    fn from_value(value: &Value) -> Self {
        match value {
            Value::Number(v) => Self::Numeric {
                last: *v,
                sum: *v,
                samples: 1,
            },
            Value::Bool(b) => Self::Boolean(*b),
            Value::Enum(s) => Self::Enum(s.clone()),
        }
    }

    fn update(&mut self, value: &Value) {
        match (self, value) {
            (
                Self::Numeric {
                    last,
                    sum,
                    samples,
                },
                Value::Number(v),
            ) => {
                *last = *v;
                *sum += *v;
                *samples += 1;
            }
            (Self::Boolean(last), Value::Bool(b)) => {
                *last = *b;
            }
            (Self::Enum(last), Value::Enum(s)) => {
                if last != s {
                    last.clone_from(s);
                }
            }
            (slot, other) => {
                *slot = Self::from_value(other);
            }
        }
    }

    fn into_update(self) -> MeasurementUpdate {
        match self {
            Self::Numeric {
                last,
                sum,
                samples,
            } => MeasurementUpdate::Numeric {
                last,
                average: sum / (samples as f64),
            },
            Self::Boolean(b) => MeasurementUpdate::Boolean(b),
            Self::Enum(s) => MeasurementUpdate::Enum(s),
        }
    }
}

impl DataAccumulator {
    fn record(&mut self, packet: &DataPacket, at: SystemTime, index: &Index) {
        let Some(def) = index.packet(packet.id) else {
            warn!(id = packet.id.0, "unknown data packet id in index");
            return;
        };
        let PacketType::Data(defs) = &def.packet_type else {
            warn!(id = packet.id.0, "packet id in DataPacket does not map to PacketType::Data");
            return;
        };

        if packet.values.len() != defs.len() {
            warn!(
                id = packet.id.0,
                expected = defs.len(),
                actual = packet.values.len(),
                "data packet value count mismatch"
            );
        }

        let window = self.packets.entry(packet.id).or_insert_with(|| PacketWindow {
            count: 0,
            last_at: None,
            last_cycle_time_ns: 0,
            cycle_sum_ns: 0,
            cycle_samples: 0,
            measurements: (0..defs.len()).map(|_| None).collect(),
            dirty: false,
        });

        window.count = window.count.saturating_add(1);
        if let Some(prev) = window.last_at
            && let Ok(delta) = at.duration_since(prev)
        {
            window.cycle_sum_ns = window.cycle_sum_ns.saturating_add(delta.as_nanos());
            window.cycle_samples = window.cycle_samples.saturating_add(1);
        }
        window.last_at = Some(at);

        for (slot, value) in window.measurements.iter_mut().zip(packet.values.iter()) {
            match slot {
                Some(acc) => acc.update(value),
                None => *slot = Some(MeasurementAccumulator::from_value(value)),
            }
        }

        window.dirty = true;
    }

    fn drain_updates(&mut self, index: &Index) -> Vec<DataPacketUpdate> {
        let mut updates = Vec::new();

        for (&id, window) in &mut self.packets {
            if !window.dirty {
                continue;
            }
            window.dirty = false;

            if window.cycle_samples > 0 {
                let avg_ns = window.cycle_sum_ns / u128::from(window.cycle_samples);
                window.last_cycle_time_ns = u64::try_from(avg_ns).unwrap_or(u64::MAX);
                window.cycle_sum_ns = 0;
                window.cycle_samples = 0;
            }

            let Some(def) = index.packet(id) else {
                continue;
            };
            let PacketType::Data(defs) = &def.packet_type else {
                continue;
            };

            let mut measurement_updates = HashMap::with_capacity(defs.len());
            for (measurement_def, slot) in defs.iter().zip(window.measurements.iter_mut()) {
                if let Some(acc) = slot.take() {
                    measurement_updates.insert(measurement_def.alias.clone(), acc.into_update());
                }
            }

            updates.push(DataPacketUpdate {
                id,
                // Raw wire bytes are not carried by `Notification`; left empty.
                hex_value: String::new(),
                count: window.count,
                cycle_time: window.last_cycle_time_ns,
                measurement_updates,
            });
        }

        updates
    }
}

// ---------------------------------------------------------------------------
// UTC Calendar Timestamp Conversion (zero external dependencies)
// ---------------------------------------------------------------------------

/// Converts a [`SystemTime`] into a UTC [`MessageTimestamp`].
fn timestamp_from_system_time(at: SystemTime) -> MessageTimestamp {
    let dur = at.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    let total_secs = dur.as_secs();
    let days = i64::try_from(total_secs / 86_400).unwrap_or(0);
    let secs_of_day = total_secs % 86_400;

    let (year, month, day) = civil_from_days(days);
    let hour = u8::try_from(secs_of_day / 3_600).unwrap_or(0);
    let minute = u8::try_from((secs_of_day % 3_600) / 60).unwrap_or(0);
    let second = u8::try_from(secs_of_day % 60).unwrap_or(0);
    let counter = u16::try_from(dur.subsec_millis()).unwrap_or(0);

    MessageTimestamp {
        counter,
        second,
        minute,
        hour,
        day,
        month,
        year,
    }
}

/// Combines the reception calendar date from `received_at` with the board's
/// [`ShortTimestamp`] time of day and raw subsecond byte.
fn timestamp_from_short(received_at: SystemTime, short: ShortTimestamp) -> MessageTimestamp {
    let date = timestamp_from_system_time(received_at);
    MessageTimestamp {
        counter: u16::from(short.subsecond),
        second: short.second,
        minute: short.minute,
        hour: short.hour,
        day: date.day,
        month: date.month,
        year: date.year,
    }
}

/// Converts days since 1970-01-01 (UTC) to `(year, month, day)` using
/// Howard Hinnant's civil calendar algorithm.
fn civil_from_days(days_since_epoch: i64) -> (u16, u8, u8) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = u64::try_from(z - era * 146_097).unwrap_or(0);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = i64::try_from(yoe).unwrap_or(0) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    (
        u16::try_from(year).unwrap_or(0),
        u8::try_from(m).unwrap_or(1),
        u8::try_from(d).unwrap_or(1),
    )
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use software_core::model::{
        Board, MacAddress, Measurement, MeasurementKind, MessageLevel, NumericKind, PacketDef,
        ProtectionPacket,
    };
    use tokio::time::{advance, timeout};

    use super::*;
    use crate::websocket::broker::Broker;

    fn sample_fixture() -> (Arc<PodData>, Arc<Index>) {
        let voltage_a = Measurement {
            id: AdjId(3001),
            alias: "voltage_battery_a".to_string(),
            name: "Voltage Battery A".to_string(),
            display_units: "V".to_string(),
            kind: MeasurementKind::Numeric {
                wire_type: NumericKind::F32,
            },
            protections: vec![],
        };
        let active = Measurement {
            id: AdjId(3002),
            alias: "is_active".to_string(),
            name: "Is Active".to_string(),
            display_units: String::new(),
            kind: MeasurementKind::Boolean,
            protections: vec![],
        };
        let state = Measurement {
            id: AdjId(3003),
            alias: "state".to_string(),
            name: "State".to_string(),
            display_units: String::new(),
            kind: MeasurementKind::Enum {
                options: vec!["Idle".to_string(), "Fault".to_string()],
            },
            protections: vec![],
        };

        let data_def = PacketDef {
            id: AdjId(551),
            board: BoardId(5),
            name: "Batteries Voltage".to_string(),
            packet_type: PacketType::Data(vec![voltage_a, active, state]),
        };
        let order_def = PacketDef {
            id: AdjId(1001),
            board: BoardId(5),
            name: "Start".to_string(),
            packet_type: PacketType::Order(vec![]),
        };
        let msg_def = PacketDef {
            id: AdjId(10),
            board: BoardId(0),
            name: "warning".to_string(),
            packet_type: PacketType::Message(MessageLevel::Warning),
        };

        let pcu = Board {
            id: BoardId(5),
            name: "PCU".to_string(),
            ip: IpAddr::from([192, 168, 0, 5]),
            mac: MacAddress([0; 6]),
            packets: HashMap::from([
                (data_def.id, data_def),
                (order_def.id, order_def),
                (msg_def.id, msg_def),
            ]),
        };

        let pod_data = Arc::new(PodData {
            boards: HashMap::from([(pcu.id, pcu)]),
        });
        let index = Arc::new(Index::new(&pod_data, None));
        (pod_data, index)
    }

    #[tokio::test]
    async fn forwards_connections_protections_messages_problems_and_orders_immediately()
        -> Result<(), Box<dyn std::error::Error>> {
        let (pod_data, index) = sample_fixture();
        let (broker, client) = Broker::new();
        let mut conn_sub = client.subscribe_connections();
        let mut msg_sub = client.subscribe_messages()?;
        let mut prot_sub = client.subscribe_protections()?;
        let broker_task = tokio::spawn(broker.run());

        let (tx, rx) = mpsc::channel(32);
        let pipe_task = spawn(Config::default(), rx, client, pod_data, index);

        // 1. Connection update
        tx.send(ToPipeline::Received(Arc::new(Notification {
            board: BoardId(5),
            at: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            event: Event::Connected,
        })))
            .await?;
        timeout(Duration::from_secs(1), conn_sub.changed()).await??;
        assert!(conn_sub.borrow_and_update()["PCU"].is_connected);

        // 2. Protection event
        let protection = ProtectionPacket {
            id: AdjId((1 << 13) | 3001),
            timestamp: ShortTimestamp {
                hour: 12,
                minute: 34,
                second: 56,
                subsecond: 7,
            },
            value: Value::Number(48.5),
        };
        tx.send(ToPipeline::Received(Arc::new(Notification {
            board: BoardId(5),
            at: UNIX_EPOCH + Duration::from_secs(1_700_000_001),
            event: Event::Received(Packet::Protection(protection.clone())),
        })))
            .await?;
        let got_prot = timeout(Duration::from_secs(1), prot_sub.recv()).await??;
        assert_eq!(got_prot, ProtectionUpdate::from(protection));

        // 3. Board message
        tx.send(ToPipeline::Received(Arc::new(Notification {
            board: BoardId(5),
            at: UNIX_EPOCH + Duration::from_secs(1_700_000_002),
            event: Event::Received(Packet::Message(MessagePacket {
                id: AdjId(10),
                timestamp: ShortTimestamp {
                    hour: 1,
                    minute: 2,
                    second: 3,
                    subsecond: 4,
                },
                origin: "pcu.c".to_string(),
                message: "temp high".to_string(),
            })),
        })))
            .await?;
        let got_msg = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
        assert_eq!(got_msg.kind, MessageKind::Warning);
        assert_eq!(got_msg.board, "PCU");
        assert_eq!(got_msg.name, "pcu.c");
        assert_eq!(got_msg.payload, MessagePayload::Text("temp high".to_string()));
        assert_eq!(got_msg.timestamp.hour, 1);
        assert_eq!(got_msg.timestamp.counter, 4);

        // 4. Problem (Fatal -> Fault)
        tx.send(ToPipeline::Problem(Problem {
            at: UNIX_EPOCH + Duration::from_secs(1_700_000_003),
            board: Some(BoardId(5)),
            kind: ProblemKind::Fatal,
            text: "decode failed".to_string(),
        }))
            .await?;
        let got_problem = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
        assert_eq!(got_problem.kind, MessageKind::Fault);
        assert_eq!(got_problem.board, "PCU");
        assert_eq!(
            got_problem.payload,
            MessagePayload::Text("decode failed".to_string())
        );

        // 5. OrderSent & OrderFailed
        tx.send(ToPipeline::OrderSent {
            at: UNIX_EPOCH + Duration::from_secs(1_700_000_004),
            board: Some(BoardId(5)),
            order: OrderPacket::new(AdjId(1001), vec![]),
        })
            .await?;
        let got_sent = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
        assert_eq!(got_sent.kind, MessageKind::Info);
        assert_eq!(got_sent.name, "1001");
        assert_eq!(got_sent.board, "PCU");

        tx.send(ToPipeline::OrderFailed {
            at: UNIX_EPOCH + Duration::from_secs(1_700_000_005),
            order: OrderPacket::new(AdjId(1001), vec![]),
            reason: "board disconnected".to_string(),
        })
            .await?;
        let got_failed = timeout(Duration::from_secs(1), msg_sub.recv()).await??;
        assert_eq!(got_failed.kind, MessageKind::Warning);
        assert_eq!(got_failed.name, "1001");
        assert_eq!(
            got_failed.payload,
            MessagePayload::Text("board disconnected".to_string())
        );

        drop(tx);
        timeout(Duration::from_secs(1), pipe_task).await??;
        timeout(Duration::from_secs(1), broker_task).await??;
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn batches_data_every_100ms_with_window_average_last_and_cycle_time()
        -> Result<(), Box<dyn std::error::Error>> {
        let (pod_data, index) = sample_fixture();
        let (broker, client) = Broker::new();
        let mut data_sub = client.subscribe_data();
        let broker_task = tokio::spawn(broker.run());

        let (tx, rx) = mpsc::channel(32);
        let pipe_task = spawn(Config::default(), rx, client, pod_data, index);
        tokio::task::yield_now().await;

        let t0 = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let samples = [
            (t0, 10.0, false, "Idle"),
            (t0 + Duration::from_millis(20), 20.0, true, "Idle"),
            (t0 + Duration::from_millis(50), 30.0, true, "Fault"),
        ];

        for (at, voltage, active, state) in samples {
            tx.send(ToPipeline::Received(Arc::new(Notification {
                board: BoardId(5),
                at,
                event: Event::Received(Packet::Data(DataPacket::new(
                    AdjId(551),
                    vec![
                        Value::Number(voltage),
                        Value::Bool(active),
                        Value::Enum(state.to_string()),
                    ],
                ))),
            })))
                .await?;
        }
        tokio::task::yield_now().await;

        // First 100 ms tick flushes pipeline -> broker; next 100 ms tick flushes broker -> watch.
        advance(Duration::from_millis(100)).await;
        tokio::task::yield_now().await;
        advance(Duration::from_millis(100)).await;
        timeout(Duration::from_millis(10), data_sub.changed()).await??;

        let first = data_sub.borrow_and_update()[&551].clone();
        assert_eq!(first.count, 3);
        // Deltas were 20 ms and 30 ms -> average 25 ms = 25_000_000 ns.
        assert_eq!(first.cycle_time, 25_000_000);
        assert_eq!(
            first.measurement_updates["voltage_battery_a"],
            MeasurementUpdate::Numeric {
                last: 30.0,
                average: 20.0,
            }
        );
        assert_eq!(
            first.measurement_updates["is_active"],
            MeasurementUpdate::Boolean(true)
        );
        assert_eq!(
            first.measurement_updates["state"],
            MeasurementUpdate::Enum("Fault".to_string())
        );

        // Next window resets the measurement average while preserving cumulative count.
        tx.send(ToPipeline::Received(Arc::new(Notification {
            board: BoardId(5),
            at: t0 + Duration::from_millis(150),
            event: Event::Received(Packet::Data(DataPacket::new(
                AdjId(551),
                vec![
                    Value::Number(50.0),
                    Value::Bool(false),
                    Value::Enum("Idle".to_string()),
                ],
            ))),
        })))
            .await?;

        // Dropping `tx` flushes remaining data immediately and stops both tasks cleanly.
        drop(tx);
        timeout(Duration::from_secs(1), pipe_task).await??;
        timeout(Duration::from_secs(1), broker_task).await??;

        let second = data_sub.borrow_and_update()[&551].clone();
        assert_eq!(second.count, 4);
        assert_eq!(second.cycle_time, 100_000_000);
        assert_eq!(
            second.measurement_updates["voltage_battery_a"],
            MeasurementUpdate::Numeric {
                last: 50.0,
                average: 50.0,
            }
        );
        Ok(())
    }

    #[test]
    fn utc_calendar_conversion_handles_epoch_and_leap_day() {
        let epoch = timestamp_from_system_time(UNIX_EPOCH);
        assert_eq!(
            epoch,
            MessageTimestamp {
                counter: 0,
                second: 0,
                minute: 0,
                hour: 0,
                day: 1,
                month: 1,
                year: 1970,
            }
        );

        // 2024-02-29 13:45:09.250 UTC = 1_709_214_309 s + 250 ms
        let leap = timestamp_from_system_time(
            UNIX_EPOCH + Duration::from_secs(1_709_214_309) + Duration::from_millis(250),
        );
        assert_eq!(
            leap,
            MessageTimestamp {
                counter: 250,
                second: 9,
                minute: 45,
                hour: 13,
                day: 29,
                month: 2,
                year: 2024,
            }
        );
    }
}