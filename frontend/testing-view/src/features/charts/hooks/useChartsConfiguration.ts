import { useEffect } from "react";
import { MOCK_CHARTS } from "../../../mocks/chartsConfigurations";
import { useStore } from "../../../store/store";

export function useChartsConfiguration() {
  const appMode = useStore((s) => s.appMode);
  const setCharts = useStore((s) => s.setCharts);

  useEffect(() => {
    // In mock mode, fill an empty app with mock charts. The charts are saved,
    // so they must not replace the ones of the user
    const { charts } = useStore.getState();
    const hasCharts = Object.values(charts).some((list) => list.length > 0);
    if (appMode === "mock" && !hasCharts) {
      setCharts(MOCK_CHARTS);
    }

    // In other case, persisted zustand value is used
  }, [appMode, setCharts]);
}
