import { Dialog } from "@base-ui/react";
import { socketService } from "@hyperloopupv/frontend-kit/core";
import { Badge, Button } from "@hyperloopupv/frontend-kit";
import {
  AlertTriangle,
  CheckCircle2,
  Loader2,
  X,
} from "@hyperloopupv/frontend-kit/icons";
import { useEffect, useState, useTransition } from "react";
import { config } from "../../../config";
import { DEFAULT_CONFIG } from "../../constants/defaultConfig";
import { useStore } from "../../store/store";
import type { ConfigData } from "../../types/common/config";
import { SettingsForm } from "./SettingsForm";

const errorText = (error: unknown) =>
  error instanceof Error ? error.message : String(error);

/**
 * The dialog's content. The popup unmounts when the dialog closes, so
 * every opening starts from a fresh read of config.json.
 */
const SettingsPanel = () => {
  const setSettingsOpen = useStore((s) => s.setSettingsOpen);
  const setRestarting = useStore((s) => s.setRestarting);
  const setConfig = useStore((s) => s.setConfig);
  // Without Electron (a browser in development) there is no file to read.
  const [localConfig, setLocalConfig] = useState<ConfigData | null>(() =>
    window.electronAPI ? null : DEFAULT_CONFIG,
  );
  const [isSynced, setIsSynced] = useState(false);
  const [isSaving, startSaving] = useTransition();
  /** Invalid fields, by path. Save is disabled while there is any. */
  const [errors, setErrors] = useState<Record<string, string>>({});
  /** Why config.json could not be read or written, if it could not. */
  const [fileError, setFileError] = useState<string | null>(null);

  useEffect(() => {
    if (!window.electronAPI) {
      console.log("Electron API not available. Using default config.");
      return;
    }
    let active = true;
    window.electronAPI.getConfig().then(
      (config) => {
        if (!active) return;
        setLocalConfig(config);
        setConfig(config);
        setIsSynced(true);
      },
      (error: unknown) => {
        // Never offer to save a made-up config over the real one.
        console.error("Error loading config:", error);
        if (!active) return;
        setFileError(
          `Could not read config.json (${errorText(error)}). Fix it from Tools > Open config.json.`,
        );
      },
    );
    return () => {
      active = false;
    };
  }, [setConfig]);

  const handleErrorChange = (path: string, error: string | null) =>
    setErrors((current) => {
      if (!error) {
        const rest = { ...current };
        delete rest[path];
        return rest;
      }
      return { ...current, [path]: error };
    });

  const invalidCount = Object.keys(errors).length;

  const handleSave = () => {
    if (!localConfig || invalidCount > 0) return;
    startSaving(async () => {
      if (window.electronAPI) {
        try {
          await window.electronAPI.saveConfig(localConfig);
        } catch (error) {
          setFileError(`Could not save config.json (${errorText(error)}).`);
          return;
        }
      } else {
        console.log("Electron API not available. Using default config.");
      }

      setRestarting(true);

      setTimeout(() => {
        socketService.connect();
        setSettingsOpen(false);
        setRestarting(false);
      }, config.SETTINGS_RESPONSE_TIMEOUT);
    });
  };

  return (
    <>
      {/* Header */}
      <div className="flex flex-col gap-2 pr-5">
        <div className="flex items-center justify-between">
          <Dialog.Title className="text-lg leading-none font-semibold">
            System Configuration
          </Dialog.Title>

          <Badge className="gap-1 px-2 py-1">
            {isSynced ? (
              <>
                <CheckCircle2 className="h-3 w-3" /> Synced with backend
              </>
            ) : (
              <>
                <AlertTriangle className="h-3 w-3" /> Not synced with real
                configuration
              </>
            )}
          </Badge>
        </div>
      </div>

      <p className="text-muted-foreground text-sm">
        The backend configuration, config.json. Saving stops the backend and
        returns to the selector, which starts it again with these settings. An
        empty number uses the default of the backend.
      </p>

      {fileError && (
        <p className="border-destructive/50 text-destructive rounded-md border px-3 py-2 text-sm">
          {fileError}
        </p>
      )}

      {/* Body */}
      <div className="flex-1 overflow-y-auto px-1">
        {localConfig && (
          <SettingsForm
            config={localConfig}
            onChange={setLocalConfig}
            errors={errors}
            onErrorChange={handleErrorChange}
          />
        )}
      </div>

      {/* Footer */}
      <div className="flex flex-col-reverse gap-2 border-t pt-4 sm:flex-row sm:items-center sm:justify-end">
        {invalidCount > 0 && (
          <span className="text-destructive text-xs sm:mr-auto">
            {invalidCount} invalid {invalidCount === 1 ? "field" : "fields"}
          </span>
        )}
        <Button variant="ghost" onClick={() => setSettingsOpen(false)}>
          Cancel
        </Button>
        <Button
          onClick={handleSave}
          disabled={isSaving || !localConfig || invalidCount > 0}
        >
          {isSaving ? (
            <>
              <Loader2 className="h-4 w-4 animate-spin" /> Saving...
            </>
          ) : (
            "Save Changes"
          )}
        </Button>
      </div>
    </>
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
          <SettingsPanel />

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
