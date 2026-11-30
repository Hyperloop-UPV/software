// Putting two sessions on one time axis. Each session counts time from its own
// start, taken as the first sample among the measurements being compared, so
// two runs of the same test line up at t = 0 whatever the clock said.
import type { SeriesData } from "../../types/plotStudio";

/** Earliest first sample among `series`, in ms; 0 when there is none. */
export function sessionOrigin(series: Iterable<SeriesData>): number {
  let origin = Infinity;
  for (const data of series)
    if (data.time.length > 0) origin = Math.min(origin, data.time[0]);
  return Number.isFinite(origin) ? origin : 0;
}

/** `data` with every timestamp moved by `deltaMs`; the values are shared. */
export function shiftSeries(data: SeriesData, deltaMs: number): SeriesData {
  if (deltaMs === 0) return data;
  const time = new Float64Array(data.time.length);
  for (let i = 0; i < time.length; i++) time[i] = data.time[i] + deltaMs;
  return { time, value: data.value };
}
