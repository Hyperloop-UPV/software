// Where session B is opened: a folder dropped here, the browse button (the
// native dialog in the desktop app, <input webkitdirectory> in a browser), or
// a recent session. The folder is read exactly like session A, but into the
// Comparator's own slice.
import { Button } from "@hyperloopupv/frontend-kit/components";
import { FolderOpen } from "@hyperloopupv/frontend-kit/icons";
import { cn } from "@hyperloopupv/frontend-kit/lib";
import { useRef, useState } from "react";
import { useSessionFolder } from "../../hooks/useSessionFolder";
import { readDirectoryEntry } from "../../lib/session/readDirectory";
import { useStore } from "../../store/store";
import type { DroppedFile } from "../../types/session";
import RecentSessions from "../sidebar/RecentSessions";

export default function ComparedSessionPicker() {
  const openComparedSession = useStore((s) => s.openComparedSession);
  const isLoading = useStore((s) => s.isComparedLoading);
  const comparedError = useStore((s) => s.comparedError);
  const inputRef = useRef<HTMLInputElement>(null);
  // Counts nested dragenter/dragleave pairs so the highlight does not flicker.
  const dragCounter = useRef(0);
  const [isDragOver, setIsDragOver] = useState(false);
  // The desktop app opens B by path, which also remembers it as recent.
  const { canOpenPaths, pickFolder, failure, dismissFailure } =
    useSessionFolder("B");
  const error = failure?.message ?? comparedError;

  const open = (files: DroppedFile[]) => {
    dismissFailure();
    void openComparedSession(files);
  };

  const browse = () => {
    if (canOpenPaths) void pickFolder();
    else inputRef.current?.click();
  };

  return (
    <div className="mt-6 text-left">
      <input
        ref={inputRef}
        type="file"
        className="hidden"
        aria-label="Session B folder"
        onChange={(event) => {
          const files = event.target.files;
          if (files && files.length > 0) open(Array.from(files));
          event.target.value = "";
        }}
        {...{ webkitdirectory: "" }}
      />
      <div
        aria-label="Drop session B here"
        onDragEnter={(event) => {
          event.preventDefault();
          if (event.dataTransfer.items[0]?.kind !== "file") return;
          dragCounter.current += 1;
          setIsDragOver(true);
        }}
        onDragLeave={() => {
          dragCounter.current -= 1;
          if (dragCounter.current === 0) setIsDragOver(false);
        }}
        onDragOver={(event) => event.preventDefault()}
        onDrop={async (event) => {
          event.preventDefault();
          dragCounter.current = 0;
          setIsDragOver(false);
          const entry = event.dataTransfer.items[0]?.webkitGetAsEntry();
          if (!entry?.isDirectory) return;
          open(
            await readDirectoryEntry(
              entry as FileSystemDirectoryEntry,
              entry.name,
            ),
          );
        }}
        className={cn(
          "flex min-h-[7rem] flex-col items-center justify-center gap-2 rounded-lg border-2 border-dashed p-4 transition-colors",
          isDragOver
            ? "border-primary bg-primary/5"
            : "border-muted-foreground/20 hover:border-muted-foreground/40",
        )}
      >
        <FolderOpen
          className={cn(
            "size-6",
            isDragOver ? "text-primary" : "text-muted-foreground/50",
          )}
        />
        <p className="text-muted-foreground text-xs">
          {isLoading
            ? "Loading…"
            : isDragOver
              ? "Release to open"
              : "Drop the folder of session B here"}
        </p>
        <Button
          variant="outline"
          size="sm"
          disabled={isLoading}
          onClick={browse}
        >
          Browse…
        </Button>
      </div>
      {error && (
        <p className="mt-2 text-xs text-amber-600 dark:text-amber-400">
          {error}
        </p>
      )}
      <RecentSessions target="B" />
    </div>
  );
}
