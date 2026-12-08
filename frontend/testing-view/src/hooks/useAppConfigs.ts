import { useFetchConfig } from "@hyperloopupv/frontend-kit/hooks";
import { useEffect } from "react";
import { useStore } from "../store/store";
import type { OrdersData, PacketsData } from "../types/data/board";
import type { ProtectionsData } from "../types/data/protection";

const useAppConfigs = (isConnected: boolean) => {
  const backendUrl =
    import.meta.env.VITE_BACKEND_URL ?? "http://127.0.0.1:4000/backend";
  const setConfig = useStore((s) => s.setConfig);

  useEffect(() => {
    window.electronAPI?.getConfig().then(setConfig);
  }, [setConfig]);

  const {
    data: packets,
    loading: packetsLoading,
    refetch: refetchPackets,
  } = useFetchConfig<PacketsData>(backendUrl, "adj/DataPackets");
  const {
    data: commands,
    loading: commandsLoading,
    refetch: refetchCommands,
  } = useFetchConfig<OrdersData>(backendUrl, "adj/OrderPackets");
  const { data: protections, refetch: refetchProtections } =
    useFetchConfig<ProtectionsData>(backendUrl, "adj/ProtectionPackets");

  useEffect(() => {
    if (isConnected) {
      refetchPackets();
      refetchCommands();
      refetchProtections();
    }
  }, [isConnected, refetchPackets, refetchCommands, refetchProtections]);

  return {
    packets,
    commands,
    protections,
    isLoading: packetsLoading || commandsLoading,
  };
};

export default useAppConfigs;
