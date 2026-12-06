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
 * A message as the frontend shows it. Board messages arrive like this on
 * `message/update`; protections and the backend's own messages are converted
 * to it.
 */
export type MessagePacket = {
  category?: "protection" | "message" | "backend";
  /** Message type */
  kind: "info" | "warning" | "fault" | "ok" | "panic";
  /** The message's text */
  payload: string;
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
