import { useTopic, useWebSocket } from "@hyperloopupv/frontend-kit/hooks";
import { randomId } from "@hyperloopupv/frontend-kit/lib";
import { useMemo } from "react";
import { Route, Routes } from "react-router";
import { AppModeRouter } from "./components/AppModeRouter";
import { ModeSwitcher } from "./components/devTools/ModeSwitcher";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { useChartsConfiguration } from "./features/charts/hooks/useChartsConfiguration";
import useAppConfigs from "./hooks/useAppConfigs";
import { useAppMode } from "./hooks/useAppMode";
import { useErrorHandler } from "./hooks/useErrorHandler";
import { useRestarting } from "./hooks/useRestarting";
import { useTransformedBoards } from "./hooks/useTransformedBoards";
import { AppLayout } from "./layout/AppLayout";
import {
  backendMessageToMessage,
  getBoardNames,
  getMeasurementAliases,
  keyMeasurementsByAlias,
  protectionToMessage,
} from "./lib/utils";
import { Logs } from "./pages/Logs";
import { Testing } from "./pages/Testing";
import { useStore } from "./store/store";
import type { Connection } from "./types/common/connection";
import type { BackendMessage, MessagePacket } from "./types/data/message";
import type { ProtectionUpdate } from "./types/data/protection";
import type { TelemetryData } from "./types/telemetry/telemetry";

function App() {
  const { isConnected } = useWebSocket();
  const { reportError } = useErrorHandler();

  // Fetch app configs
  const { packets, commands, protections, isLoading } =
    useAppConfigs(isConnected);

  // Determine app mode
  useAppMode(packets, commands, isLoading);

  // Show that the app is restarting after the settings are saved
  useRestarting();

  // Transform boards and store in the global store
  useTransformedBoards(packets, commands);

  // Restore charts configuration
  useChartsConfiguration();

  // Callback executed when telemetry data is received
  const addTelemetry = useStore((s) => s.addTelemetry);

  // The backend keys measurements by numeric id, the app by alias
  const telemetryCatalog = useStore((s) => s.telemetryCatalog);
  const measurementAliases = useMemo(
    () => getMeasurementAliases(telemetryCatalog),
    [telemetryCatalog],
  );

  // Protections can watch any measurement, not only telemetry ones
  const commandsCatalog = useStore((s) => s.commandsCatalog);
  const boardNames = useMemo(
    () => getBoardNames(packets, commands),
    [packets, commands],
  );

  // Subscribe to telemetry updates
  useTopic<TelemetryData>(
    "podData/update",
    (data) => {
      addTelemetry(keyMeasurementsByAlias(data, measurementAliases));
    },
    { downsample: "none", throttle: 100 },
  );

  // Callback executed when connection updates are received
  const updateConnections = useStore((s) => s.updateConnections);

  // Subscribe to connection updates
  useTopic<Record<string, Connection>>("connection/update", (data) => {
    updateConnections(data);
  });

  // Callback executed when messages are received
  const addMessage = useStore((s) => s.addMessage);

  // The backend doesn't send the category: it's the topic the message arrives on
  const handleMessage =
    (category: MessagePacket["category"]) => (data: MessagePacket) => {
      console.log("Message received:", data);
      addMessage({
        ...data,
        category,
        id: randomId(),
      });
    };

  // Each message category arrives on its own topic: message/update only
  // carries the messages boards send
  useTopic<MessagePacket>("message/update", handleMessage("message"));
  useTopic<BackendMessage>("backend/message", (message) =>
    handleMessage("backend")(backendMessageToMessage(message)),
  );

  // Callback executed when a protection triggers
  const addProtection = useStore((s) => s.addProtection);

  // Protections highlight the measurement that triggered them and are shown as messages
  useTopic<ProtectionUpdate>("protection/update", (protection) => {
    addProtection(protection);
    handleMessage("protection")(
      protectionToMessage(
        protection,
        protections?.protections ?? [],
        [telemetryCatalog, commandsCatalog],
        boardNames,
      ),
    );
  });

  return (
    <ErrorBoundary onError={reportError}>
      <AppLayout backendConnected={isConnected}>
        <AppModeRouter>
          <Routes>
            <Route path="/" element={<Testing />} />
            <Route path="/logs" element={<Logs />} />
          </Routes>
        </AppModeRouter>
        <ModeSwitcher />
      </AppLayout>
    </ErrorBoundary>
  );
}

export default App;
