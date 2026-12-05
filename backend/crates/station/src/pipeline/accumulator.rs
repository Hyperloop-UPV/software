use std::collections::HashMap;
use std::time::SystemTime;

use crate::payload::{DataPacketUpdate, MeasurementUpdate};
use software_core::model::{AdjId, DataPacket, PacketType, Value};
use software_core::protocol::Index;
use tracing::debug;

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
    /// Initializes an accumulator from the first decoded [`Value`] observed in
    /// the current flush window.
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

    /// Folds a newly received [`Value`] into this measurement's window state,
    /// updating the running sum/sample count for numbers or replacing the
    /// latest value for booleans and enums.
    fn update(&mut self, value: &Value) {
        match (self, value) {
            (Self::Numeric { last, sum, samples }, Value::Number(v)) => {
                *last = *v;
                *sum += *v;
                *samples += 1;
            }
            (Self::Boolean(last), Value::Bool(b)) => {
                *last = *b;
            }
            (Self::Enum(last), Value::Enum(s)) => {
                // `clone_from` reuses `last`'s existing heap buffer when the
                // variant changes, avoiding a fresh String allocation.
                if last != s {
                    last.clone_from(s);
                }
            }
            (slot, other) => {
                // Defensive fallback if a measurement's runtime variant ever
                // disagrees with the previous sample in the same slot.
                *slot = Self::from_value(other);
            }
        }
    }

    /// Finalizes the window accumulator into the serialized
    /// [`MeasurementUpdate`] payload, computing the arithmetic mean for
    /// numeric measurements.
    fn into_update(self) -> MeasurementUpdate {
        match self {
            Self::Numeric { last, sum, samples } => MeasurementUpdate::Numeric {
                last,
                average: sum / (samples as f64),
            },
            Self::Boolean(b) => MeasurementUpdate::Boolean(b),
            Self::Enum(s) => MeasurementUpdate::Enum(s),
        }
    }
}

impl DataAccumulator {
    /// Records one incoming [`DataPacket`] into its per-ID window, updating
    /// cumulative packet count, inter-arrival timing, and per-measurement stats.
    ///
    /// The checks below cannot fail for a packet `protocol` decoded with the
    /// same [`Index`]; they trace at `debug` so that, if they ever did, they
    /// would not flood the log at telemetry rate.
    pub(super) fn record(&mut self, packet: &DataPacket, at: SystemTime, index: &Index) {
        let Some(def) = index.packet(packet.id) else {
            debug!(id = packet.id.0, "unknown data packet id in index");
            return;
        };
        let PacketType::Data(defs) = &def.packet_type else {
            debug!(
                id = packet.id.0,
                "packet id in DataPacket does not map to PacketType::Data"
            );
            return;
        };

        if packet.values.len() != defs.len() {
            debug!(
                id = packet.id.0,
                expected = defs.len(),
                actual = packet.values.len(),
                "data packet value count mismatch"
            );
        }

        // Lazily initialize the packet's window on first arrival. Mapping over
        // `0..defs.len()` avoids requiring `Clone` on `MeasurementAccumulator`.
        let window = self
            .packets
            .entry(packet.id)
            .or_insert_with(|| PacketWindow {
                count: 0,
                last_at: None,
                last_cycle_time_ns: 0,
                cycle_sum_ns: 0,
                cycle_samples: 0,
                measurements: (0..defs.len()).map(|_| None).collect(),
                dirty: false,
            });

        window.count = window.count.saturating_add(1);
        // Rust 2024 let-chain: only accumulate cycle time when a previous
        // timestamp exists and the system clock did not step backwards.
        if let Some(prev) = window.last_at
            && let Ok(delta) = at.duration_since(prev)
        {
            window.cycle_sum_ns = window.cycle_sum_ns.saturating_add(delta.as_nanos());
            window.cycle_samples = window.cycle_samples.saturating_add(1);
        }
        window.last_at = Some(at);

        // Match positional wire values to their positional slots; `zip` stops
        // safely at the shorter slice if a count mismatch occurred.
        for (slot, value) in window.measurements.iter_mut().zip(packet.values.iter()) {
            match slot {
                Some(acc) => acc.update(value),
                None => *slot = Some(MeasurementAccumulator::from_value(value)),
            }
        }

        window.dirty = true;
    }

    /// Builds [`DataPacketUpdate`] payloads for every packet ID that received
    /// at least one frame since the last flush, resetting per-window accumulators
    /// while preserving cumulative `count` and `last_at`.
    pub(super) fn drain_updates(&mut self, index: &Index) -> Vec<DataPacketUpdate> {
        let mut updates = Vec::new();

        for (&id, window) in &mut self.packets {
            if !window.dirty {
                continue;
            }
            window.dirty = false;

            // Average inter-arrival deltas in u128 (matching `Duration::as_nanos`)
            // and clamp to `u64::MAX` on overflow instead of truncating with `as`.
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

            // `slot.take()` moves the accumulator out and resets the slot to
            // `None` in one step, preparing it cleanly for the next 100 ms window.
            let mut measurement_updates: HashMap<AdjId, MeasurementUpdate> =
                HashMap::with_capacity(defs.len());
            for (measurement_def, slot) in defs.iter().zip(window.measurements.iter_mut()) {
                if let Some(acc) = slot.take() {
                    measurement_updates.insert(measurement_def.id, acc.into_update());
                }
            }

            updates.push(DataPacketUpdate {
                id,
                count: window.count,
                cycle_time: window.last_cycle_time_ns,
                measurement_updates,
            });
        }

        updates
    }
}
