// Session slice: manages the opened log folder, fetched ADJ data, and series selection.
//
// openSession(files) reads the folder with readSessionFolder (lib/session/readSession.ts)
// and puts the result on screen; see that module for the loading stages and how a
// failed stage degrades the session status instead of aborting the load.
//
// Files are kept in sessionFiles, keyed by webkitRelativePath, for later CSV reading
// during plotting. Not persisted.
import type { StateCreator } from "zustand";
import type {
  AdjArchive,
  DroppedFile,
  LoggerSettings,
  LoggedOrder,
  SeriesKey,
  SessionStatus,
} from "../../types/session";
import { readSessionFolder } from "../../lib/session/readSession";
import type { Store } from "../store";
import {
  initialNormalDashboards,
  sessionNormalDashboards,
} from "./normalDashboardsSlice";

export interface SessionSlice {
  folderName: string | null;
  settings: LoggerSettings | null;
  adjData: AdjArchive | null;
  // Board name → array of measurement IDs found in data/<BOARD>/*.csv
  availableSeries: Record<string, string[]>;
  // Selected series keys ("BOARD/measurementId") stored as a set-like Record.
  selectedSeries: Record<SeriesKey, boolean>;
  // All session files keyed by webkitRelativePath, for later CSV reading.
  sessionFiles: Map<string, DroppedFile>;
  orders: LoggedOrder[];
  isLoading: boolean;
  // Persistent — reflects the currently open session, cleared only by clearSession.
  sessionStatus: SessionStatus | null;
  // Transient — set once per openSession() call, meant to auto-dismiss as a toast.
  // Kept separate from sessionStatus so dismissing the toast doesn't blank the badge.
  sessionStatusToast: SessionStatus | null;
  // Open/closed state of the "Session" collapsible in the sidebar. A loaded
  // session starts closed to prioritise the series list; it also auto-closes
  // on the first measurement selection when the user has opened it.
  isSessionPanelOpen: boolean;

  // Accepts files from <input webkitdirectory> or a directory drop traversal.
  openSession: (files: DroppedFile[]) => Promise<void>;
  toggleSeries: (key: SeriesKey) => void;
  clearSelectedSeries: () => void;
  clearSession: () => void;
  setSessionPanelOpen: (open: boolean) => void;
  setSessionStatusToast: (status: SessionStatus | null) => void;
}

export const createSessionSlice: StateCreator<Store, [], [], SessionSlice> = (set) => ({
  folderName: null,
  settings: null,
  adjData: null,
  availableSeries: {},
  selectedSeries: {},
  sessionFiles: new Map(),
  orders: [],
  isLoading: false,
  sessionStatus: null,
  sessionStatusToast: null,
  isSessionPanelOpen: true,

  openSession: async (files) => {
    try {
      set({ isLoading: true });
      const session = await readSessionFolder(files);
      set({
        folderName: session.folderName,
        settings: session.settings,
        adjData: session.adjData,
        availableSeries: session.availableSeries,
        ...sessionNormalDashboards(session.folderName, session.availableSeries),
        selectedSeries: {},
        comparedSelection: {},
        comparatorOffsetMs: 0,
        alignedOrder: null,
        sessionFiles: session.files,
        orders: session.orders,
        isLoading: false,
        isSessionPanelOpen: false,
        sessionStatus: session.status,
        sessionStatusToast: session.status,
      });
    } catch (err) {
      // Last-resort net for genuinely unexpected exceptions (e.g. a DroppedFile.text()
      // I/O rejection) — the staged reading should make this rare.
      const status: SessionStatus = { level: "error", message: String(err), adj: null };
      set({ isLoading: false, sessionStatus: status, sessionStatusToast: status });
    }
  },

  toggleSeries: (key) =>
    set((s) => {
      const wasSelected = Object.values(s.selectedSeries).filter(Boolean).length > 0;
      const nextSelectedSeries = {
        ...s.selectedSeries,
        [key]: !s.selectedSeries[key],
      };
      const isSelectedNow = Object.values(nextSelectedSeries).filter(Boolean).length > 0;
      // Auto-close only on the 0 → 1 transition — not on every later toggle,
      // so reopening it manually and checking more boxes doesn't re-close it.
      const justSelectedFirst = !wasSelected && isSelectedNow;
      return {
        selectedSeries: nextSelectedSeries,
        ...(justSelectedFirst ? { isSessionPanelOpen: false } : {}),
      };
    }),

  clearSelectedSeries: () => set({ selectedSeries: {} }),

  setSessionPanelOpen: (open) => set({ isSessionPanelOpen: open }),

  setSessionStatusToast: (status) => set({ sessionStatusToast: status }),

  // Closing a session also tears down everything built from it in Plot
  // Studio — plots, loaded CSV signals, and composed operations/transforms
  // (derived from those same CSVs) — since none of it means anything once
  // its source session is gone.
  clearSession: () =>
    set({
      folderName: null,
      ...initialNormalDashboards(),
      settings: null,
      adjData: null,
      availableSeries: {},
      selectedSeries: {},
      comparedSelection: {},
      comparatorOffsetMs: 0,
      alignedOrder: null,
      sessionFiles: new Map(),
      orders: [],
      sessionStatus: null,
      sessionStatusToast: null,
      isSessionPanelOpen: true,
      studioPlots: new Map(),
      studioFiles: new Map(),
      studioOperations: new Map(),
      studioTransforms: new Map(),
    }),
});
