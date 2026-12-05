import type { CatalogItem, Item } from "../common/item";

/**
 * Variable definition. Sometimes also called Measurement. This is the same thing.\
 * The app identifies it by its `alias` (live values, charts, logger).
 * Protections point to it by its numeric `id`.
 */
export type Variable = {
  id: number;
  alias: string;
  name: string;
  /** Wire type for numbers (like "float32"), "boolean", or an enum with its options */
  type: string | { type: "enum"; options: string[] };
  display_units: string;
};

export type TelemetryVariable = Variable;

/**
 * Definition of a telemetry packet as it arrives from the backend.
 */
export type RawPacket = Item & {
  type: string;
  measurements: TelemetryVariable[];
};

/**
 * Definition of a telemetry catalog item as it arrives from the backend and my label.
 */
export type TelemetryCatalogItem = CatalogItem & RawPacket;
