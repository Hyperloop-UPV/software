import { create } from "zustand";
import { persist } from "zustand/middleware";
import {
  createChartsSlice,
  type ChartsSlice,
} from "../features/charts/store/chartsSlice";
import {
  createFilteringSlice,
  type FilteringSlice,
} from "../features/filtering/store/filteringSlice";
import {
  createRightSidebarSlice,
  type RightSidebarSlice,
} from "../features/workspace/store/rightSidebarSlice";
import {
  createWorkspacesSlice,
  type WorkspacesSlice,
} from "../features/workspace/store/workspacesSlice";
import { createAppSlice, type AppSlice } from "./slices/appSlice";
import { createCatalogSlice, type CatalogSlice } from "./slices/catalogSlice";
import {
  createConnectionsSlice,
  type ConnectionsSlice,
} from "./slices/connectionsSlice";
import {
  createMessagesSlice,
  type MessagesSlice,
} from "./slices/messagesSlice";
import {
  createTelemetrySlice,
  type TelemetrySlice,
} from "./slices/telemetrySlice";

export type Store = AppSlice &
  CatalogSlice &
  WorkspacesSlice &
  TelemetrySlice &
  RightSidebarSlice &
  ConnectionsSlice &
  MessagesSlice &
  ChartsSlice &
  FilteringSlice;

type PersistedStore = {
  charts: Store["charts"];
  workspaces: Store["workspaces"];
  activeWorkspace: Store["activeWorkspace"];
  colorScheme: Store["colorScheme"];
  isDarkMode: Store["isDarkMode"];
  testingPage: Store["testingPage"];
  workspaceFilters: Store["workspaceFilters"];
  knownItems: Store["knownItems"];
};

export const useStore = create<Store>()(
  // devtools(
  persist(
    (...a) => ({
      ...createAppSlice(...a),
      ...createCatalogSlice(...a),
      ...createWorkspacesSlice(...a),
      ...createTelemetrySlice(...a),
      ...createRightSidebarSlice(...a),
      ...createConnectionsSlice(...a),
      ...createMessagesSlice(...a),
      ...createChartsSlice(...a),
      ...createFilteringSlice(...a),
    }),
    {
      // Partial persist
      name: "testing-view-storage",
      version: 1,
      migrate: (persistedState: unknown, version: number) => {
        const state = persistedState as PersistedStore;
        if (version < 1) {
          // Remove keybindings that use number keys (0-9) or Backspace
          const strip = (workspace: Store["workspaces"][number]): Store["workspaces"][number] => ({
            ...workspace,
            keyBindings: (workspace.keyBindings ?? []).filter(
              (b) => !/^\d$/.test(b.key) && b.key !== "Backspace",
            ),
          });
          if (state.workspaces) state.workspaces = state.workspaces.map(strip);
          if (state.activeWorkspace) state.activeWorkspace = strip(state.activeWorkspace);
        }
        return state;
      },
      onRehydrateStorage: () => () => {
        document.documentElement.setAttribute("data-store-hydrated", "true");
      },
      partialize: (state) => ({
        // Charts
        charts: state.charts,

        // Workspaces
        workspaces: state.workspaces,
        activeWorkspace: state.activeWorkspace,

        // User preferences
        colorScheme: state.colorScheme,
        isDarkMode: state.isDarkMode,
        testingPage: state.testingPage,

        // Workspace UI state
        workspaceFilters: state.workspaceFilters,
        knownItems: state.knownItems,
      }),
    },
  ),
  // { name: "Testing View Store" },
  // ),
);
