// CSVs of one session, read in a worker the first time they are asked for and
// kept while that session stays open; another session starts an empty cache.
// Comparator keeps one per session, so reopening B never re-reads A.
import { useEffect, useMemo, useState } from "react";
import { parseCSVInWorker } from "../lib/plotStudio/csv";
import { getEnumLabels } from "../lib/plotStudio/units";
import type { SeriesData } from "../types/plotStudio";
import type { AdjArchive, DroppedFile } from "../types/session";

export interface CsvSource {
  folderName: string;
  files: Map<string, DroppedFile>;
  timeUnit: string;
  adjData: AdjArchive | null;
}

const NONE = new Map<string, SeriesData>();

/**
 * `ids` ("BOARD/measId") the session did not record are skipped, not errors.
 * Timestamps are kept as logged, not shifted to start at zero, so signals of
 * the same session stay aligned with each other.
 */
export function useSessionCsvs(source: CsvSource | null, ids: string[]) {
  const cache = useMemo(
    () => ({
      source,
      data: new Map<string, SeriesData>(),
      errors: new Map<string, string>(),
    }),
    [source],
  );
  const [loaded, setLoaded] = useState<{
    source: CsvSource | null;
    data: Map<string, SeriesData>;
  } | null>(null);

  useEffect(() => {
    const source = cache.source;
    if (!source) return;
    let cancelled = false;
    const load = async () => {
      for (const id of ids) {
        if (cancelled) return;
        if (cache.data.has(id) || cache.errors.has(id)) continue;
        const slash = id.indexOf("/");
        const file = source.files.get(
          `${source.folderName}/data/${id.slice(0, slash)}/${id.slice(slash + 1)}.csv`,
        );
        if (!file) continue;
        try {
          const data = await parseCSVInWorker(
            file,
            source.timeUnit,
            getEnumLabels(source.adjData, id),
            false,
          );
          if (cancelled) return;
          if (data.time.length === 0)
            throw new Error("CSV contains no plottable samples");
          cache.data.set(id, data);
        } catch (error) {
          if (cancelled) return;
          cache.errors.set(
            id,
            error instanceof Error
              ? error.message
              : "Could not read this signal",
          );
        } finally {
          if (!cancelled) setLoaded({ source, data: new Map(cache.data) });
        }
      }
    };
    void load();
    return () => {
      cancelled = true;
    };
  }, [ids, cache]);

  return {
    data: loaded?.source === cache.source ? loaded.data : NONE,
    errors: cache.errors,
  };
}
