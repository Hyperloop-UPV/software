// Comparator mode: the second session (B), compared against the session open
// in the sidebar (A). B is read the same way as A (readSessionFolder) but kept
// apart from the session slice, so opening or closing it never disturbs Normal
// or Simple mode. Not persisted.
import type { StateCreator } from "zustand";
import { readSessionFolder } from "../../lib/session/readSession";
import type { DroppedFile, LoadedSession } from "../../types/session";
import type { Store } from "../store";

export interface ComparatorSlice {
  comparedSession: LoadedSession | null;
  isComparedLoading: boolean;
  /** Why the last folder offered as session B was not opened, if it wasn't. */
  comparedError: string | null;
  openComparedSession: (files: DroppedFile[]) => Promise<void>;
  clearComparedSession: () => void;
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
      else set({ comparedSession: session, isComparedLoading: false });
    } catch (error) {
      set({
        isComparedLoading: false,
        comparedError: error instanceof Error ? error.message : String(error),
      });
    }
  },

  clearComparedSession: () =>
    set({ comparedSession: null, comparedError: null }),
});
