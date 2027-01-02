// Saves the store in localStorage, in one key that every Testing window
// shares. A save writes the whole key, so a window must never save old data:
// each one takes in what the others save, and only saves when something of it
// changed (not on every telemetry update). What the saved fields mean, and how
// to combine them, is not decided here but in savedState.ts.

import type { PersistStorage, StorageValue } from "zustand/middleware";
import { shallow } from "zustand/shallow";

/**
 * Creates the storage of a persisted store.
 * @param onSaved - called after each write to localStorage.
 */
export function createSharedStorage<S extends object>(onSaved: () => void) {
  /** What localStorage has, as far as this window knows. */
  let saved: S | null = null;
  let isReceiving = false;

  const storage: PersistStorage<S> = {
    getItem: (name) => {
      const text = localStorage.getItem(name);
      return text ? (JSON.parse(text) as StorageValue<S>) : null;
    },
    setItem: (name, value) => {
      if (saved && shallow(saved, value.state)) return;
      // Writing back what another window just saved would never end
      if (!isReceiving) {
        localStorage.setItem(name, JSON.stringify(value));
        onSaved();
      }
      saved = value.state;
    },
    removeItem: (name) => localStorage.removeItem(name),
  };

  /** Calls `receive` with what another window saves under `name`. */
  const onReceived = (name: string, receive: (state: S) => void) =>
    window.addEventListener("storage", (event) => {
      if (event.key !== name || !event.newValue) return;
      isReceiving = true;
      try {
        receive((JSON.parse(event.newValue) as StorageValue<S>).state);
      } finally {
        isReceiving = false;
      }
    });

  return { storage, onReceived };
}
