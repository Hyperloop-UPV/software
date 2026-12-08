// Comparator mode: the second session (B), compared against the session open
// in the sidebar (A). B is read the same way as A (readSessionFolder) but kept
// apart from the session slice, so opening or closing it never disturbs Normal
// or Simple mode. Not persisted.
import type { StateCreator } from "zustand";
import { readSessionFolder } from "../../lib/session/readSession";
import type {
  DroppedFile,
  LoadedSession,
  SeriesKey,
} from "../../types/session";
import type { Store } from "../store";

export interface ComparatorSlice {
  comparedSession: LoadedSession | null;
  isComparedLoading: boolean;
  /** Why the last folder offered as session B was not opened, if it wasn't. */
  comparedError: string | null;
  /** Measurements of session A ("BOARD/measId") to compare, in the order
   * they were picked. Cleared whenever session A changes. */
  comparedSelection: Record<SeriesKey, boolean>;
  /** How far session B is moved along the time axis, in ms (+ is later).
   * Belongs to the pair, so changing either session resets it. */
  comparatorOffsetMs: number;
  /** An order ("<board>:<orderId>", see orderKey) B is lined up on instead of
   * the shift above; the shift is then worked out from the two sessions. */
  alignedOrder: string | null;
  /** Draw A − B under each pair of curves. A view preference: kept across
   * sessions. */
  showDifference: boolean;
  openComparedSession: (files: DroppedFile[]) => Promise<void>;
  clearComparedSession: () => void;
  toggleComparedSeries: (key: SeriesKey) => void;
  clearComparedSeries: () => void;
  /** A shift typed by hand replaces any order alignment. */
  setComparatorOffset: (offsetMs: number) => void;
  setAlignedOrder: (key: string | null) => void;
  setShowDifference: (show: boolean) => void;
}

export const createComparatorSlice: StateCreator<
  Store,
  [],
  [],
  ComparatorSlice
> = (set) => ({
  comparedSession: null,
  isComparedLoading: false,
  comparedError: null,
  comparedSelection: {},
  comparatorOffsetMs: 0,
  alignedOrder: null,
  showDifference: false,

  openComparedSession: async (files) => {
    set({ isComparedLoading: true, comparedError: null });
    try {
      const session = await readSessionFolder(files);
      // A folder with no CSVs has nothing to compare: keep the current B.
      if (session.status.level === "error")
        set({
          isComparedLoading: false,
          comparedError: session.status.message,
        });
      else
        set({
          comparedSession: session,
          isComparedLoading: false,
          comparatorOffsetMs: 0,
          alignedOrder: null,
        });
    } catch (error) {
      set({
        isComparedLoading: false,
        comparedError: error instanceof Error ? error.message : String(error),
      });
    }
  },

  clearComparedSession: () =>
    set({
      comparedSession: null,
      comparedError: null,
      comparatorOffsetMs: 0,
      alignedOrder: null,
    }),

  // Unpicking removes the key, so picking it again moves it to the end.
  toggleComparedSeries: (key) =>
    set((state) => {
      const next = { ...state.comparedSelection };
      if (next[key]) delete next[key];
      else next[key] = true;
      return { comparedSelection: next };
    }),

  clearComparedSeries: () => set({ comparedSelection: {} }),

  setComparatorOffset: (offsetMs) =>
    set({ comparatorOffsetMs: offsetMs, alignedOrder: null }),

  setAlignedOrder: (key) => set({ alignedOrder: key }),

  setShowDifference: (show) => set({ showDifference: show }),
});
