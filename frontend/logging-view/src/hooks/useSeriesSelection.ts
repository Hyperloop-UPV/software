import { useStore } from "../store/store";
import { useViewMode } from "./useViewMode";

// Sidebar checkboxes and the header always act on the visible workspace:
// Normal mode stages them in the active dashboard, Comparator picks what to
// compare, and Simple mode retains its separate bulk selection for Plot Studio.
export function useSeriesSelection() {
  const mode = useViewMode();
  const selectedSeries = useStore((state) =>
    mode === "normal"
      ? state.normalDashboards.find(
          (dashboard) => dashboard.id === state.activeNormalDashboardId,
        )!.selectedSeries
      : mode === "comparator"
        ? state.comparedSelection
        : state.selectedSeries,
  );
  const toggleSeries = useStore((state) =>
    mode === "normal"
      ? state.toggleNormalSeries
      : mode === "comparator"
        ? state.toggleComparedSeries
        : state.toggleSeries,
  );
  const clearSelectedSeries = useStore((state) =>
    mode === "normal"
      ? state.clearNormalSeries
      : mode === "comparator"
        ? state.clearComparedSeries
        : state.clearSelectedSeries,
  );
  const isSelectionLocked = useStore(
    (state) =>
      mode === "normal" &&
      !!state.normalDashboards.find(
        (dashboard) => dashboard.id === state.activeNormalDashboardId,
      )?.locked,
  );
  return {
    selectedSeries,
    toggleSeries,
    clearSelectedSeries,
    isSelectionLocked,
  };
}
