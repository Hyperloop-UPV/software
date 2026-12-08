// Putting two sessions on one time axis. Each session counts time from its own
// start, taken as the first sample among the measurements being compared, so
// two runs of the same test line up at t = 0 whatever the clock said. Session B
// can then be shifted by hand, or so that an order sent in both runs lines up.
import type { SeriesData } from "../../types/plotStudio";
import { alignOnGrid } from "../normal/formula";
import type { LoggedOrder } from "../../types/session";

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

/** Identifies an order across sessions: the board it went to and its id. */
export const orderKey = (order: LoggedOrder) => `${order.to}:${order.orderId}`;

/** Orders sent in both sessions, once each, in the order A first sent them. */
export function sharedOrders(
  ordersA: LoggedOrder[],
  ordersB: LoggedOrder[],
): { key: string; name: string; to: string }[] {
  const inB = new Set(ordersB.map(orderKey));
  const seen = new Set<string>();
  const shared: { key: string; name: string; to: string }[] = [];
  for (const order of ordersA) {
    const key = orderKey(order);
    if (!inB.has(key) || seen.has(key)) continue;
    seen.add(key);
    shared.push({ key, name: order.name, to: order.to });
  }
  return shared;
}

/**
 * The shift of session B that puts the first `key` order of B where the first
 * one of A is, each counted from its session's origin; null when either
 * session never sent it.
 */
export function orderOffset(
  key: string,
  ordersA: LoggedOrder[],
  originA: number,
  ordersB: LoggedOrder[],
  originB: number,
): number | null {
  const a = ordersA.find((order) => orderKey(order) === key);
  const b = ordersB.find((order) => orderKey(order) === key);
  if (!a || !b) return null;
  return (
    (a.absoluteTime ?? a.time) -
    originA -
    ((b.absoluteTime ?? b.time) - originB)
  );
}

/**
 * A − B over the time both cover, on the timestamps of the denser one, the
 * other interpolated onto them the way formulas align their inputs. null when
 * the two never overlap in time.
 */
export function differenceSeries(
  a: SeriesData,
  b: SeriesData,
): SeriesData | null {
  const aligned = alignOnGrid([
    { data: a, discrete: false },
    { data: b, discrete: false },
  ]);
  if (!aligned) return null;
  const {
    grid,
    values: [valuesA, valuesB],
  } = aligned;
  const value = new Float64Array(grid.length);
  for (let i = 0; i < grid.length; i++) value[i] = valuesA[i] - valuesB[i];
  return { time: grid, value };
}
