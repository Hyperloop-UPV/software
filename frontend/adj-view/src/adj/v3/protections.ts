// Turns the protections of a v3 measurement into what the UI shows. This is the
// only place that interprets an AdjProtection (packet id, bounds, message).
import type { ProtectionMeta } from "../v2/AdjViewerTabs";
import type { AdjMeasurementV3, AdjProtection, AdjProtectionType } from "./types";

// A triggered protection travels as its own packet, whose uint16 id packs the
// protection's position (1-7) in the top 3 bits and the measurement id in the
// other 13 (backend: crates/core/src/adj/raw/loader.rs).
const MEASUREMENT_ID_BITS = 13;
const MAX_MEASUREMENT_ID = (1 << MEASUREMENT_ID_BITS) - 1;
const MAX_POSITION = 7;

const TIME_UNIT_SECONDS: Record<string, number> = { us: 1e-6, ms: 1e-3, s: 1, m: 60, h: 3600 };

function protectionPacketId(measurementId: number | string, position: number): number | undefined {
  if (typeof measurementId !== "number") return undefined;
  if (measurementId > MAX_MEASUREMENT_ID || position > MAX_POSITION) return undefined;
  return (position << MEASUREMENT_ID_BITS) | measurementId;
}

function timeSeconds(time: string | undefined): number {
  const match = time?.match(/^(\d+)(us|ms|s|m|h)$/);
  return match ? Number(match[1]) * TIME_UNIT_SECONDS[match[2]] : 0;
}

function boundText(value: number, measurement: AdjMeasurementV3): string {
  // Same "index: name" form as the enum values in the Measurements tab.
  if (measurement.type === "enum") {
    const name = measurement.enumValues?.[value];
    return name === undefined ? String(value) : `${value}: ${name}`;
  }
  if (measurement.type === "bool") return value === 0 ? "false" : "true";
  return String(value);
}

function limitText(protection: AdjProtection, measurement: AdjMeasurementV3): string {
  const bounds = protection.value.map((v) => boundText(v, measurement));
  const text = bounds.length > 1 ? `[${bounds.join(", ")}]` : (bounds[0] ?? "—");
  return measurement.displayUnits ? `${text} ${measurement.displayUnits}` : text;
}

function messageText(
  protection: AdjProtection,
  limit: string,
  definition: AdjProtectionType | undefined,
): string | undefined {
  const timed = protection.time !== undefined && definition?.textTime !== undefined;
  const template = timed ? definition?.textTime : definition?.text;
  // One pass, so a "%" inside the limit (a unit) isn't taken for a placeholder.
  return template?.replace(/\{\}|%/g, (slot) => (slot === "{}" ? limit : timed ? protection.time! : "<value>"));
}

export function describeProtections(
  measurement: AdjMeasurementV3,
  types: Record<string, AdjProtectionType>,
): ProtectionMeta[] {
  return (measurement.protections ?? []).map((protection, index) => {
    const position = index + 1;
    const limit = limitText(protection, measurement);
    return {
      position,
      type: protection.type,
      limit,
      severity: protection.fault === false ? "warning" : "fault",
      time: protection.time,
      timeSeconds: timeSeconds(protection.time),
      packetId: protectionPacketId(measurement.id, position),
      message: messageText(protection, limit, types[protection.type]),
    };
  });
}
