import type { BoardName } from "./board";

/**
 * Defines current moment in time.\
 * **Be careful** as there is no way to check if a timestamp is unique,
 * because seconds basically don't tell us anything in the context of high-frequency systems.
 */
export type MessageTimestamp = {
  second: number;
  minute: number;
  hour: number;
  day: number;
  month: number;
  year: number;
};

/**
 * Possible payloads for a `ok`, `warning` and `fault` messages.
 */
export type DetailedPayload =
  | {
      kind: "LOWER_BOUND" | "UPPER_BOUND";
      data: { bound: number; value: number };
    }
  | { kind: "OUT_OF_BOUNDS"; data: { bounds: [number, number]; value: number } }
  | { kind: "EQUALS"; data: { value: number } }
  | { kind: "NOT_EQUALS"; data: { want: number; value: number } }
  | {
      kind: "TIME_ACCUMULATION";
      data: { value: number; bound: number; timelimit: number };
    }
  | { kind: "ERROR_HANDLER" | "WARNING"; data: string };

/**
 * Definition of a MessagePacket as it arrives from the backend.
 */
export type MessagePacket = {
  category?: "protection" | "message" | "backend";
  /** Message type */
  kind: "info" | "warning" | "fault" | "ok" | "panic";
  /** For `info` messages, the payload is a string.
   * For `warning`, `fault` and `ok` messages, the payload is a DetailedPayload.
   * For `panic` it's to be defined.
   */
  payload: string | DetailedPayload;
  board: BoardName;
  /** Where on the board it was produced, like a source file. Empty for the backend's own messages */
  origin?: string;
  name: string;
  timestamp: MessageTimestamp;
};

/**
 * Message the backend itself produces, as it arrives on `backend/message`.
 */
export type BackendMessage = {
  kind: "info" | "warning" | "fault" | "panic";
  /** Board it concerns, null when it concerns no single board */
  board: BoardName | null;
  text: string;
  timestamp: MessageTimestamp;
};

/**
 * Message definition on frontend.
 */
export type Message = MessagePacket & {
  /** Unique message id generated on frontend for React keys */
  id: string;
};
