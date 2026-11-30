// One card per measurement picked in the sidebar. A measurement that session B
// did not record is still listed, so it is clear why it has no comparison.
import { AlertTriangle } from "@hyperloopupv/frontend-kit/icons";
import { useMemo } from "react";
import { getSignalName, getSignalUnits } from "../../lib/plotStudio/units";
import { useStore } from "../../store/store";

export default function ComparedMeasurements({ ids }: { ids: string[] }) {
  const adjData = useStore((s) => s.adjData);
  const compared = useStore((s) => s.comparedSession)!;
  const inSessionB = useMemo(
    () =>
      new Set(
        Object.entries(compared.availableSeries).flatMap(([board, measIds]) =>
          measIds.map((measId) => `${board}/${measId}`),
        ),
      ),
    [compared],
  );

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-4">
      {ids.map((id) => {
        const slash = id.indexOf("/");
        const name = getSignalName(adjData, id) ?? id.slice(slash + 1);
        const units = getSignalUnits(adjData, id);
        return (
          <section
            key={id}
            aria-label={`Comparison of ${id}`}
            className="border-border bg-card shrink-0 rounded-lg border"
          >
            <div className="flex items-center gap-2 border-b px-3 py-2 text-xs">
              <span className="font-medium">
                {id.slice(0, slash)} / {name}
              </span>
              {units && (
                <span className="text-muted-foreground">({units})</span>
              )}
            </div>
            {inSessionB.has(id) ? (
              <p className="text-muted-foreground px-3 py-4 text-xs">
                Recorded in both sessions.
              </p>
            ) : (
              <p className="flex items-center gap-1.5 px-3 py-4 text-xs text-amber-600 dark:text-amber-400">
                <AlertTriangle className="size-3.5 shrink-0" />
                Not recorded in session B.
              </p>
            )}
          </section>
        );
      })}
    </div>
  );
}
