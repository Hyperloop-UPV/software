import type { Protection } from "./commandCatalogItem";
import type { MessageTimestamp } from "./message";

/**
 * Protection event as it arrives from the backend on `protection/update`.
 */
export type ProtectionUpdate = {
  /**
   * Compound id: `(position << 13) | measurementId`.\
   * The low 13 bits are the numeric ADJ id of the measurement that triggered it.
   */
  id: number;
  /** Value of the measurement that triggered the protection */
  value: number | boolean | string;
  /** When it triggered: the board's time of day and the date the backend received it */
  timestamp: MessageTimestamp;
};

/**
 * Protection definition as it arrives from `GET /backend/adj/ProtectionPackets`.
 */
export type ProtectionDefinition = Protection & {
  name: string;
  board_id: number;
  /** Numeric id of the measurement it watches */
  measurement_id: number;
};

/**
 * Final type of the result of the protections fetching (`GET /backend/adj/ProtectionPackets`).\
 * Its `info` (display templates) is not used.
 */
export type ProtectionsData = {
  protections: ProtectionDefinition[];
};
