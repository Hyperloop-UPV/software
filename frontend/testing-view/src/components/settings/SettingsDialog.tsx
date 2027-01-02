import { Dialog } from "@base-ui/react";
import { X } from "@hyperloopupv/frontend-kit/icons";
import { useAdjBoards } from "../../hooks/useAdjBoards";
import { useStore } from "../../store/store";
import { SettingsPanel } from "./SettingsPanel";

/**
 * The dialog's content. The popup unmounts when the dialog closes, so
 * every opening starts from a fresh read of config.json.
 */
const SettingsDialogContent = () => {
  const setSettingsOpen = useStore((s) => s.setSettingsOpen);
  const setConfig = useStore((s) => s.setConfig);
  const backendBoards = useStore((s) => s.boards);
  // The backend did not start: the ADJ it downloaded still has its boards.
  const hasBackendBoards = backendBoards.length > 0;
  const downloadedBoards = useAdjBoards({ skip: hasBackendBoards });

  return (
    <SettingsPanel
      title={
        <Dialog.Title className="text-lg leading-none font-semibold">
          System Configuration
        </Dialog.Title>
      }
      savingNote="Saving stops the backend, closes every window and opens everything again with these settings."
      boards={hasBackendBoards ? backendBoards : downloadedBoards}
      onLoad={setConfig}
      // After saving, Electron restarts the app from here (see useRestarting)
      onClose={() => setSettingsOpen(false)}
    />
  );
};

export const SettingsDialog = () => {
  const isSettingsOpen = useStore((s) => s.isSettingsOpen);
  const setSettingsOpen = useStore((s) => s.setSettingsOpen);

  return (
    <Dialog.Root open={isSettingsOpen} onOpenChange={setSettingsOpen}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/50" />
        <Dialog.Popup className="bg-background fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] max-w-2xl min-w-[800px] -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border p-6 shadow-lg">
          <SettingsDialogContent />

          {/* Close button */}
          <Dialog.Close className="absolute top-4 right-4 rounded-xs opacity-70 transition-opacity hover:opacity-100 disabled:pointer-events-none [&_svg]:pointer-events-none [&_svg:not([class*='size-'])]:size-4">
            <X />
            <span className="sr-only">Close</span>
          </Dialog.Close>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
};
