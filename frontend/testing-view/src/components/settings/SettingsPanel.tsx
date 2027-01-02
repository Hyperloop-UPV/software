import { Badge, Button } from "@hyperloopupv/frontend-kit";
import {
  AlertTriangle,
  CheckCircle2,
  Loader2,
} from "@hyperloopupv/frontend-kit/icons";
import { useEffect, useState, useTransition, type ReactNode } from "react";
import { DEFAULT_CONFIG } from "../../constants/defaultConfig";
import type { ConfigData } from "../../types/common/config";
import type { BoardName } from "../../types/data/board";
import { SettingsForm } from "./SettingsForm";

const errorText = (error: unknown) =>
  error instanceof Error ? error.message : String(error);

interface SettingsPanelProps {
  title: ReactNode;
  /** What saving does, shown under the title. */
  savingNote: string;
  /** The boards of the ADJ; empty while they are not known. */
  boards: readonly BoardName[];
  /** Called with config.json once it is read. Keep the same function. */
  onLoad?: (config: ConfigData) => void;
  /** Called after saving, and by Cancel. */
  onClose: () => void;
}

/**
 * The settings: config.json, read when this mounts, in a form that writes it
 * back. Testing View shows it in a dialog, and the mode selector in a window
 * of its own, so it must not use Testing View's store.
 */
export const SettingsPanel = ({
  title,
  savingNote,
  boards,
  onLoad,
  onClose,
}: SettingsPanelProps) => {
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
        onLoad?.(config);
        setIsSynced(true);
      },
      (error: unknown) => {
        // Never offer to save a made-up config over the real one.
        console.error("Error loading config:", error);
        if (!active) return;
        setFileError(
          `Could not read config.json (${errorText(error)}). Fix it from Tools > Open config.json, in any view.`,
        );
      },
    );
    return () => {
      active = false;
    };
  }, [onLoad]);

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

      onClose();
    });
  };

  return (
    <>
      {/* Header */}
      <div className="flex flex-col gap-2 pr-5">
        <div className="flex items-center justify-between">
          {title}

          <Badge className="gap-1 px-2 py-1">
            {isSynced ? (
              <>
                <CheckCircle2 className="h-3 w-3" /> Synced with config.json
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
        The backend configuration, config.json. {savingNote} An empty number
        uses the default of the backend.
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
            boards={boards}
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
        <Button variant="ghost" onClick={onClose}>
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
