// One card per measurement picked in the sidebar, drawing session A solid and
// session B dashed in the same colour, every chart on the same time axis and
// zooming together, over the statistics of the visible window. A measurement that session B did not record is still
// listed, so it is clear why it has nothing to compare against.
import { AlertTriangle } from "@hyperloopupv/frontend-kit/icons";
import * as echarts from "echarts";
import { useEffect, useMemo, useState } from "react";
import type { Comparison } from "../../hooks/useComparison";
import { useStore } from "../../store/store";
import type { ComparedMeasurement } from "../../types/comparator";
import type {
  ComparisonSignal,
  TimeDomain,
  TimeRange,
  TimeUnit,
} from "../../types/normal";
import ComparisonChart from "../normal/ComparisonChart";
import ComparatorStatistics from "./ComparatorStatistics";

const SYNC_GROUP = "comparator";
/** The palette's gray: neutral, so A − B never reads as a third session. */
const DIFFERENCE_COLOR = "#7f7f7f";
const TIME_UNIT: TimeUnit = "s";
const ignore = () => {};

function MeasurementCard({
  measurement,
  domain,
  range,
  onRangeChange,
  isDarkMode,
}: {
  measurement: ComparedMeasurement;
  domain: TimeDomain;
  range: TimeRange;
  onRangeChange: (range: TimeRange) => void;
  isDarkMode: boolean;
}) {
  const { id, board, name, units, a, b, inSessionB, errors } = measurement;
  // The session letter takes the board's place, so the tooltip and the
  // state timeline read "A / velocity" and "B / velocity".
  const signals = useMemo(() => {
    const { name, units, enumLabels, discrete, color } = measurement;
    const base = { name, units, enumLabels, discrete, color };
    const signals: ComparisonSignal[] = [];
    if (measurement.a)
      signals.push({ ...base, id: `A:${id}`, board: "A", data: measurement.a });
    if (measurement.b)
      signals.push({
        ...base,
        id: `B:${id}`,
        board: "B",
        data: measurement.b,
        dashed: true,
      });
    // On an axis of its own (a different unit key), so a small difference
    // between two large curves is still readable.
    if (measurement.difference)
      signals.push({
        id: `A−B:${id}`,
        board: "A − B",
        name,
        units: `Δ ${units ?? ""}`.trim(),
        discrete: false,
        color: DIFFERENCE_COLOR,
        data: measurement.difference,
      });
    return signals;
  }, [measurement, id]);
  const notices = [
    errors.a && `Session A: ${errors.a}`,
    errors.b && `Session B: ${errors.b}`,
    !inSessionB && "Not recorded in session B.",
  ].filter((notice): notice is string => !!notice);
  const loading = (!a && !errors.a) || (inSessionB && !b && !errors.b);

  return (
    <section
      aria-label={`Comparison of ${id}`}
      className="border-border bg-card flex shrink-0 flex-col rounded-lg border"
    >
      <div className="flex items-center gap-2 border-b px-3 py-2 text-xs">
        <span className="font-medium">
          {board} / {name}
        </span>
        {units && <span className="text-muted-foreground">({units})</span>}
        {loading && (
          <span className="text-muted-foreground ml-auto">Loading…</span>
        )}
      </div>
      {notices.map((notice) => (
        <p
          key={notice}
          className="flex items-center gap-1.5 px-3 pt-2 text-xs text-amber-600 dark:text-amber-400"
        >
          <AlertTriangle className="size-3.5 shrink-0" />
          {notice}
        </p>
      ))}
      {signals.length > 0 && (
        <div className="h-64 min-h-0">
          <ComparisonChart
            locked={false}
            signals={signals}
            domain={domain}
            range={range}
            timeUnit={TIME_UNIT}
            normalized={false}
            isDarkMode={isDarkMode}
            syncGroup={SYNC_GROUP}
            orders={[]}
            showOrders={false}
            markers={[]}
            band={null}
            timeline={measurement.discrete}
            fitY={false}
            cursors={null}
            onCursorAt={ignore}
            onRangeChange={onRangeChange}
            onMarkerAt={ignore}
          />
        </div>
      )}
    </section>
  );
}

export default function ComparedMeasurements({
  comparison: { measurements, domain },
}: {
  comparison: Comparison;
}) {
  const isDarkMode = useStore((s) => s.isDarkMode);
  const [range, setRange] = useState<TimeRange>({ start: 0, end: 100 });

  // Zooming one chart zooms them all, as soon as the gesture happens.
  useEffect(() => {
    echarts.connect(SYNC_GROUP);
    return () => {
      echarts.disconnect(SYNC_GROUP);
    };
  }, []);

  const span = domain.endMs - domain.startMs;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-4">
        {measurements.map((measurement) => (
          <MeasurementCard
            key={measurement.id}
            measurement={measurement}
            domain={domain}
            range={range}
            onRangeChange={setRange}
            isDarkMode={isDarkMode}
          />
        ))}
      </div>
      <ComparatorStatistics
        measurements={measurements}
        startMs={domain.startMs + (span * range.start) / 100}
        endMs={domain.startMs + (span * range.end) / 100}
        timeUnit={TIME_UNIT}
      />
    </div>
  );
}
