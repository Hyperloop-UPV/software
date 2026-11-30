// Comparator mode sets two logging sessions against each other: session A is
// the one open in the sidebar, session B is opened on this page.
import { GitCompare } from "@hyperloopupv/frontend-kit/icons";
import { useMemo } from "react";
import EmptyView from "../components/EmptyView";
import ComparatorToolbar from "../components/comparator/ComparatorToolbar";
import ComparedMeasurements from "../components/comparator/ComparedMeasurements";
import ComparedSessionPicker from "../components/comparator/ComparedSessionPicker";
import { useComparison } from "../hooks/useComparison";
import RecentSessions from "../components/sidebar/RecentSessions";
import { useStore } from "../store/store";

export default function ComparatorPage() {
  const folderName = useStore((s) => s.folderName);
  const hasComparedSession = useStore((s) => s.comparedSession !== null);
  const comparedSelection = useStore((s) => s.comparedSelection);
  // Stable while the selection is, so CSV loading is not restarted by renders.
  const ids = useMemo(
    () => Object.keys(comparedSelection),
    [comparedSelection],
  );
  const comparison = useComparison(ids);
  if (!folderName) {
    return (
      <EmptyView
        icon={GitCompare}
        title="Open a logging session"
        description="Load session A from the left sidebar, then open a second session here to compare them."
      >
        <RecentSessions />
      </EmptyView>
    );
  }
  if (!hasComparedSession) {
    return (
      <EmptyView
        icon={GitCompare}
        title="Open a session to compare"
        description={`Session A is ${folderName}. Open session B to compare its measurements against it.`}
      >
        <ComparedSessionPicker />
      </EmptyView>
    );
  }
  return (
    <div className="flex h-full min-h-0 flex-col">
      <ComparatorToolbar offsetMs={comparison.offsetMs} />
      {ids.length > 0 ? (
        <ComparedMeasurements comparison={comparison} />
      ) : (
        <EmptyView
          icon={GitCompare}
          title="Choose what to compare"
          description="Select measurements of session A in the left sidebar to compare them with session B."
        />
      )}
    </div>
  );
}
