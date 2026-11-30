// The measurements picked in Comparator, read from both sessions and put on
// one time axis, each session counting from its own start (sessionOrigin) and
// session B moved by the time shift, or lined up on an order. The order's
// shift is worked out here, on every change, because it depends on the origins
// and they move as measurements are added.
import { useMemo } from "react";
import {
  differenceSeries,
  orderOffset,
  sessionOrigin,
  shiftSeries,
} from "../lib/comparator/align";
import { traceColor } from "../lib/plotStudio/palette";
import {
  getEnumLabels,
  getSignalName,
  getSignalUnits,
  isDiscreteMeasurement,
} from "../lib/plotStudio/units";
import { useStore } from "../store/store";
import type { ComparedMeasurement } from "../types/comparator";
import type { TimeDomain } from "../types/normal";
import type { SeriesData } from "../types/plotStudio";
import { useSessionCsvs, type CsvSource } from "./useSessionCsvs";

export interface Comparison {
  measurements: ComparedMeasurement[];
  domain: TimeDomain;
  /** The shift applied to session B, typed or worked out from an order. */
  offsetMs: number;
}

export function useComparison(ids: string[]): Comparison {
  const folderName = useStore((s) => s.folderName);
  const sessionFiles = useStore((s) => s.sessionFiles);
  const timeUnit = useStore((s) => s.settings?.time_unit ?? "ms");
  const adjData = useStore((s) => s.adjData);
  const compared = useStore((s) => s.comparedSession);
  const typedOffsetMs = useStore((s) => s.comparatorOffsetMs);
  const alignedOrder = useStore((s) => s.alignedOrder);
  const ordersA = useStore((s) => s.orders);
  const showDifference = useStore((s) => s.showDifference);

  const sourceA = useMemo<CsvSource | null>(
    () =>
      folderName
        ? { folderName, files: sessionFiles, timeUnit, adjData }
        : null,
    [folderName, sessionFiles, timeUnit, adjData],
  );
  const sourceB = useMemo<CsvSource | null>(
    () =>
      compared && {
        folderName: compared.folderName,
        files: compared.files,
        timeUnit: compared.settings?.time_unit ?? "ms",
        adjData: compared.adjData,
      },
    [compared],
  );
  const { data: dataA, errors: errorsA } = useSessionCsvs(sourceA, ids);
  const { data: dataB, errors: errorsB } = useSessionCsvs(sourceB, ids);

  // Shifting copies the timestamps, so each copy is kept while its source
  // array and shift stay the same; a difference is kept while both curves
  // it comes from are.
  const cache = useMemo(
    () => ({
      shifted: new WeakMap<SeriesData, { deltaMs: number; data: SeriesData }>(),
      differences: new WeakMap<
        SeriesData,
        { b: SeriesData; data: SeriesData | null }
      >(),
    }),
    [],
  );

  return useMemo(() => {
    const shift = (data: SeriesData | undefined, deltaMs: number) => {
      if (!data) return undefined;
      const cached = cache.shifted.get(data);
      if (cached?.deltaMs === deltaMs) return cached.data;
      const result = shiftSeries(data, deltaMs);
      cache.shifted.set(data, { deltaMs, data: result });
      return result;
    };
    const difference = (a: SeriesData, b: SeriesData) => {
      const cached = cache.differences.get(a);
      if (cached?.b === b) return cached.data;
      const data = differenceSeries(a, b);
      cache.differences.set(a, { b, data });
      return data;
    };
    const loadedOf = (data: Map<string, SeriesData>) =>
      ids.flatMap((id) => data.get(id) ?? []);
    const originA = sessionOrigin(loadedOf(dataA));
    const originB = sessionOrigin(loadedOf(dataB));
    const offsetMs =
      (alignedOrder !== null
        ? orderOffset(
            alignedOrder,
            ordersA,
            originA,
            compared?.orders ?? [],
            originB,
          )
        : null) ?? typedOffsetMs;
    const inSessionB = new Set(
      Object.entries(compared?.availableSeries ?? {}).flatMap(
        ([board, measIds]) => measIds.map((measId) => `${board}/${measId}`),
      ),
    );

    const measurements = ids.map((id, index): ComparedMeasurement => {
      const slash = id.indexOf("/");
      const discrete = isDiscreteMeasurement(adjData, id);
      const a = shift(dataA.get(id), -originA);
      const b = shift(dataB.get(id), offsetMs - originB);
      // States have no meaningful difference, only whether they match.
      const diff =
        showDifference && !discrete && a && b ? difference(a, b) : null;
      return {
        id,
        board: id.slice(0, slash),
        name: getSignalName(adjData, id) ?? id.slice(slash + 1),
        units: getSignalUnits(adjData, id),
        enumLabels: getEnumLabels(adjData, id),
        discrete,
        color: traceColor(index),
        a,
        b,
        ...(diff ? { difference: diff } : {}),
        inSessionB: inSessionB.has(id),
        errors: { a: errorsA.get(id), b: errorsB.get(id) },
      };
    });

    let startMs = Infinity;
    let endMs = -Infinity;
    for (const measurement of measurements)
      for (const data of [measurement.a, measurement.b])
        if (data && data.time.length > 0) {
          startMs = Math.min(startMs, data.time[0]);
          endMs = Math.max(endMs, data.time[data.time.length - 1]);
        }
    const domain =
      startMs < endMs ? { startMs, endMs } : { startMs: 0, endMs: 1 };
    return { measurements, domain, offsetMs };
  }, [
    ids,
    dataA,
    dataB,
    errorsA,
    errorsB,
    compared,
    typedOffsetMs,
    alignedOrder,
    ordersA,
    showDifference,
    adjData,
    cache,
  ]);
}
