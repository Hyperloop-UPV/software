import { useEffect } from "react";
import { useStore } from "../store/store";

/**
 * Shows that the app is restarting, in every window and not only in the one
 * that saved the settings. Electron closes the windows and opens them again,
 * so there is nothing to undo.
 */
export function useRestarting() {
  useEffect(
    () =>
      window.electronAPI?.onRestarting(() => {
        const { setRestarting, setSettingsOpen } = useStore.getState();
        setSettingsOpen(false);
        setRestarting(true);
      }),
    [],
  );
}
