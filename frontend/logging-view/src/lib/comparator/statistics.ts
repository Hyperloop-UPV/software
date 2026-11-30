// Statistics of one measurement in both sessions over the same stretch of the
// shared time axis, and how A differs from B (A − B, like the difference
// signal). Session B is already shifted, so the window is the one on screen.
import type { SeriesData } from "../../types/plotStudio";
import { summarizeWindow } from "../normal/statistics";

export type WindowSummary = NonNullable<ReturnType<typeof summarizeWindow>>;

export interface ComparedStatistics {
  a: WindowSummary | null;
  b: WindowSummary | null;
  /** A − B of each statistic; null unless both sessions have samples. */
  delta: { min: number; max: number; mean: number; std: number } | null;
}

export function compareWindow(
  a: SeriesData | undefined,
  b: SeriesData | undefined,
  startMs: number,
  endMs: number,
): ComparedStatistics {
  const summaryA = a ? summarizeWindow(a, startMs, endMs) : null;
  const summaryB = b ? summarizeWindow(b, startMs, endMs) : null;
  return {
    a: summaryA,
    b: summaryB,
    delta:
      summaryA && summaryB
        ? {
            min: summaryA.min - summaryB.min,
            max: summaryA.max - summaryB.max,
            mean: summaryA.mean - summaryB.mean,
            std: summaryA.std - summaryB.std,
          }
        : null,
  };
}
