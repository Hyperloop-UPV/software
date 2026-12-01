use std::collections::HashMap;
use std::time::SystemTime;

use crate::payload::{DataPacketUpdate, MeasurementUpdate};
use software_core::model::{AdjId, DataPacket, PacketType, Value};
use software_core::protocol::Index;
use tracing::warn;

/// Accumulates `Data` packets per packet ID across each flush window.
#[derive(Debug, Default)]
pub(super) struct DataAccumulator {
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
    pub(super) fn record(&mut self, packet: &DataPacket, at: SystemTime, index: &Index) {
        let Some(def) = index.packet(packet.id) else {
            warn!(id = packet.id.0, "unknown data packet id in index");
            return;
        };
        let PacketType::Data(defs) = &def.packet_type else {
            warn!(
                id = packet.id.0,
                "packet id in DataPacket does not map to PacketType::Data"
            );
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

    pub(super) fn drain_updates(&mut self, index: &Index) -> Vec<DataPacketUpdate> {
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