import { debounce } from "lodash";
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
import { pickSaved, receiveSaved, type SavedState } from "./savedState";
import { createSharedStorage } from "./sharedStorage";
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
import { getWindowWorkspace, setWindowWorkspace } from "./windowWorkspace";

export type Store = AppSlice &
  CatalogSlice &
  WorkspacesSlice &
  TelemetrySlice &
  RightSidebarSlice &
  ConnectionsSlice &
  MessagesSlice &
  ChartsSlice &
  FilteringSlice;

const STORAGE_KEY = "testing-view-storage";

/** Chromium can take over 50 s to write localStorage to disk. Without
 * asking for it, a crash loses the changes made until then. */
const saveToDisk = debounce(() => window.electronAPI?.flushStorage(), 250);

const { storage, onReceived } = createSharedStorage<SavedState>(saveToDisk);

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
      name: STORAGE_KEY,
      storage,
      version: 1,
      migrate: (persistedState: unknown, version: number) => {
        const state = persistedState as SavedState;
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
      partialize: (state) => pickSaved(state),
    },
  ),
  // { name: "Testing View Store" },
  // ),
);

onReceived(STORAGE_KEY, (received) =>
  useStore.setState(receiveSaved(useStore.getState(), received)),
);

// The saved active workspace is the one of the last window that changed it.
// A window that is opened again goes back to its own
const { workspaces } = useStore.getState();
const ownWorkspace = workspaces.find(({ id }) => id === getWindowWorkspace());
if (ownWorkspace) useStore.setState({ activeWorkspace: ownWorkspace });

setWindowWorkspace(useStore.getState().activeWorkspace?.id);
useStore.subscribe(({ activeWorkspace }, previous) => {
  if (activeWorkspace?.id !== previous.activeWorkspace?.id)
    setWindowWorkspace(activeWorkspace?.id);
});
