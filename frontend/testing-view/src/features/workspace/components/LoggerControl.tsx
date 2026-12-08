import { Button, Separator } from "@hyperloopupv/frontend-kit";
import { FolderOpen, Settings2 } from "@hyperloopupv/frontend-kit/icons";
import { cn } from "@hyperloopupv/frontend-kit/lib";
import { get } from "lodash";
import { LOGGER_CONTROL_CONFIG } from "../../../constants/loggerControlConfig";
import { useLogger } from "../../../hooks/useLogger";
import { useOpenFolder } from "../../../hooks/useOpenFolder";
import { useStore } from "../../../store/store";

interface LoggerControlProps {
  disabled: boolean;
}

export const LoggerControl = ({ disabled }: LoggerControlProps) => {
  const { status, startLogging, stopLogging } = useLogger();
  const { openFolder } = useOpenFolder();
  const openFilterDialog = useStore((s) => s.openFilterDialog);
  const filteredCount = useStore((state) => state.getFilteredCount("logs"));
  const loggingPath = useStore((s) => {
    const path = get(s.config, "logging.logging_path");
    return typeof path === "string" ? path : undefined;
  });

  const handleToggle = () => {
    if (status === "loading") return;

    if (status === "recording") {
      stopLogging();
    } else {
      startLogging();
    }
  };

  const config = LOGGER_CONTROL_CONFIG[status];

  return (
    <div className="bg-background flex items-center gap-1 rounded-lg border p-1 shadow-sm">
      {/* Status Indicator & Title */}
      <div className="flex items-center gap-2 px-2 py-1">
        <div className="relative flex size-2 items-center justify-center">
          {status === "recording" && (
            <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-red-400 opacity-75"></span>
          )}
          <span
            className={cn(
              "relative inline-flex size-2 rounded-full",
              config.color,
            )}
          ></span>
        </div>
        <div className="flex flex-col">
          <span className="text-muted-foreground text-[11px] leading-none font-bold tracking-wider uppercase">
            Logger
          </span>
          <span className="text-xs leading-tight font-medium">
            {config.text}
          </span>
        </div>
      </div>

      <Separator orientation="vertical" className="mx-1 h-6" />

      {/* Control Buttons */}
      <div className="flex items-center gap-0.5">
        <Button
          variant="ghost"
          size="icon"
          className={cn("h-8 w-8 transition-colors", config.className)}
          onClick={handleToggle}
          title={config.text}
          disabled={disabled || status === "loading"}
        >
          {config.icon}
        </Button>

        <Button
          variant="ghost"
          size="icon"
          className="text-muted-foreground hover:text-foreground h-8 w-8"
          onClick={() => openFolder(loggingPath)}
          title="Open logs folder"
          disabled={disabled}
        >
          <FolderOpen size={14} />
        </Button>

        <Button
          variant="ghost"
          size="icon"
          className="text-muted-foreground hover:text-foreground relative h-8 w-8"
          onClick={() => openFilterDialog("logs")}
          title="Configure Logger Variables"
          disabled={disabled || status === "loading" || status === "recording"}
        >
          <Settings2 size={14} />
          <span className="bg-primary text-primary-foreground absolute -top-1 -right-1 flex h-4 min-w-4 items-center justify-center rounded-xl px-1 text-[11px] font-bold shadow-sm">
            {filteredCount}
          </span>
        </Button>
      </div>
    </div>
  );
};
