// Statistics of the compared measurements inside the visible window: a row
// for session A, one for session B and their difference (A − B). States of an
// enum have no meaningful min or mean, so only their sample counts are shown.
import { useMemo } from "react";
import { compareWindow } from "../../lib/comparator/statistics";
import type { ComparedMeasurement } from "../../types/comparator";
import { TIME_DIVISORS, type TimeUnit } from "../../types/normal";

const format = (value: number) =>
  value.toLocaleString(undefined, { maximumSignificantDigits: 6 });

const COLUMNS = ["Samples", "Min", "Max", "Mean", "Std"];

export default function ComparatorStatistics({
  measurements,
  startMs,
  endMs,
  timeUnit,
}: {
  measurements: ComparedMeasurement[];
  /** The visible window on the shared time axis, in ms. */
  startMs: number;
  endMs: number;
  /** Unit the window length is labelled in. */
  timeUnit: TimeUnit;
}) {
  const rows = useMemo(
    () =>
      measurements.map((measurement) => ({
        measurement,
        stats: compareWindow(measurement.a, measurement.b, startMs, endMs),
      })),
    [measurements, startMs, endMs],
  );
  const span = (endMs - startMs) / TIME_DIVISORS[timeUnit];

  return (
    <section
      aria-label="Window statistics"
      className="flex max-h-60 shrink-0 flex-col border-t"
    >
      <div className="flex items-center gap-2 px-4 py-2 text-xs">
        <span className="font-medium">Window statistics</span>
        <span className="text-muted-foreground tabular-nums">
          {span.toLocaleString(undefined, { maximumFractionDigits: 3 })}{" "}
          {timeUnit} visible
        </span>
      </div>
      <div className="min-h-0 overflow-auto px-4 pb-2">
        <table className="w-full text-right text-[11px] whitespace-nowrap tabular-nums">
          <thead className="bg-background text-muted-foreground sticky top-0">
            <tr>
              {["Measurement", "Session", ...COLUMNS].map((label, index) => (
                <th
                  key={label}
                  scope="col"
                  className={`px-3 py-2 font-medium ${index === 0 ? "pl-0 text-left" : index === 1 ? "text-left" : ""}`}
                >
                  {label}
                </th>
              ))}
            </tr>
          </thead>
          {rows.map(({ measurement, stats }) => {
            const { id, board, name, units, discrete, color } = measurement;
            const sessionRows = [
              { label: "A", summary: stats.a },
              { label: "B", summary: stats.b },
            ];
            return (
              <tbody key={id} aria-label={`Statistics of ${id}`}>
                {sessionRows.map(({ label, summary }, index) => (
                  <tr
                    key={label}
                    className={
                      index === 0 ? "border-border border-t" : undefined
                    }
                  >
                    {index === 0 && (
                      <th
                        scope="rowgroup"
                        rowSpan={discrete ? 2 : 3}
                        className="py-1.5 pr-3 text-left align-top font-normal"
                      >
                        <span className="inline-flex items-center gap-2">
                          <span
                            className="size-1.5 shrink-0 rounded-full"
                            style={{ backgroundColor: color }}
                          />
                          <span className="max-w-56 truncate">
                            <span className="text-muted-foreground">
                              {board} /{" "}
                            </span>
                            {name}
                            {units && (
                              <span className="text-muted-foreground">
                                {" "}
                                ({units})
                              </span>
                            )}
                          </span>
                        </span>
                      </th>
                    )}
                    <th
                      scope="row"
                      className="text-muted-foreground px-3 py-1.5 text-left font-medium"
                    >
                      {label}
                    </th>
                    {summary ? (
                      <>
                        <td className="px-3 py-1.5">
                          {summary.count.toLocaleString()}
                        </td>
                        {[
                          summary.min,
                          summary.max,
                          summary.mean,
                          summary.std,
                        ].map((value, column) => (
                          <td key={column} className="px-3 py-1.5">
                            {discrete ? "—" : format(value)}
                          </td>
                        ))}
                      </>
                    ) : (
                      <td
                        colSpan={COLUMNS.length}
                        className="text-muted-foreground px-3 py-1.5"
                      >
                        No samples in the window
                      </td>
                    )}
                  </tr>
                ))}
                {!discrete && (
                  <tr className="font-medium">
                    <th
                      scope="row"
                      className="text-muted-foreground px-3 py-1.5 text-left font-medium"
                    >
                      A − B
                    </th>
                    <td className="text-muted-foreground px-3 py-1.5">—</td>
                    {stats.delta ? (
                      [
                        stats.delta.min,
                        stats.delta.max,
                        stats.delta.mean,
                        stats.delta.std,
                      ].map((value, column) => (
                        <td key={column} className="px-3 py-1.5">
                          {format(value)}
                        </td>
                      ))
                    ) : (
                      <td
                        colSpan={COLUMNS.length - 1}
                        className="text-muted-foreground px-3 py-1.5"
                      >
                        —
                      </td>
                    )}
                  </tr>
                )}
              </tbody>
            );
          })}
        </table>
      </div>
    </section>
  );
}
