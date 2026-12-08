// Types for Comparator mode, which sets session A (the one open in the
// sidebar) against session B (opened on the Comparator page).
import type { SeriesData } from "./plotStudio";

/** One measurement of both sessions, on the shared time axis. */
export interface ComparedMeasurement {
  /** "BOARD/measId", the same in both sessions. */
  id: string;
  board: string;
  name: string;
  units?: string;
  enumLabels?: string[];
  discrete: boolean;
  color: string;
  /** Session A's samples in ms from A's start; absent while loading. */
  a?: SeriesData;
  /** Session B's samples in ms from B's start; absent while loading. */
  b?: SeriesData;
  /** A − B where both sessions have samples; set only while it is shown. */
  difference?: SeriesData;
  /** False when session B did not record this measurement. */
  inSessionB: boolean;
  /** Why a session's CSV could not be read, by session. */
  errors: { a?: string; b?: string };
}
