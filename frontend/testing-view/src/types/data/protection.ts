import type { Protection } from "./commandCatalogItem";

/**
 * Time of day at which the board detected the protection.\
 * It carries no date: it is the day the protection was received.
 */
export type ProtectionTimestamp = {
  hour: number;
  minute: number;
  second: number;
  /** Raw sub-second byte from the board (its unit is not settled yet) */
  subsecond: number;
};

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
  timestamp: ProtectionTimestamp;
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
