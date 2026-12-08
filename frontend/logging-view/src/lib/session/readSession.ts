// Reading a session folder into plain data, without touching the store, so
// the open session and the Comparator's second session load the same way.
//
// Flow: read logger_settings.json → scan data/ entries → fetch ADJ archive →
//       parse order/order.csv → compute the session status.
//
// Files are keyed by webkitRelativePath ("folder/data/BOARD/meas.csv") and kept
// for later CSV reading during plotting.
//
// Reading never aborts the whole load on a settings or ADJ failure — each stage
// is independently fallible so a session can still open in CSV-only "degraded"
// mode. See SessionStatus (types/session.ts) for the resulting green/yellow/red
// cascade.
import { parseOrdersCsv } from "../orders";
import { loggerVersion } from "./loggerVersion";
import type {
  AdjArchive,
  AdjStatus,
  DroppedFile,
  LoadedSession,
  LoggedOrder,
  LoggerSettings,
  SessionStatus,
} from "../../types/session";

const ADJ_ARCHIVE_URL = (hash: string) =>
  `https://hyperloop-upv.github.io/ADJ-Archive/storage/commit-${hash}.json`;

type SettingsIssue = "missing" | "malformed" | null;

function computeSessionStatus(
  settingsIssue: SettingsIssue,
  availableSeries: Record<string, string[]>,
  adjStatus: AdjStatus | null,
): SessionStatus {
  const hasCsv = Object.keys(availableSeries).length > 0;

  if (settingsIssue === null) {
    return {
      level: "ok",
      message: "Session loaded correctly.",
      adj: adjStatus,
    };
  }

  if (hasCsv) {
    const reason =
      settingsIssue === "malformed"
        ? "logger_settings.json is malformed"
        : "logger_settings.json not found";
    return {
      level: "degraded",
      message: `${reason} — showing CSV data only.`,
      adj: adjStatus,
    };
  }

  const reason =
    settingsIssue === "malformed"
      ? "logger_settings.json is malformed and no CSV data was found"
      : "No logger_settings.json or CSV data was found";
  return {
    level: "error",
    message: `${reason} in this folder.`,
    adj: adjStatus,
  };
}

/** Accepts files from <input webkitdirectory> or a directory drop traversal. */
export async function readSessionFolder(
  files: DroppedFile[],
): Promise<LoadedSession> {
  // Derive the session folder name from the first file's relative path.
  const folderName = files[0]?.webkitRelativePath.split("/")[0] ?? "Session";

  // Stage 1: locate + parse logger_settings.json at the folder root (2 path
  // segments). A missing or malformed file doesn't abort the load — it just
  // downgrades the eventual status to "degraded"/"error" below.
  let settings: LoggerSettings | null = null;
  let settingsIssue: SettingsIssue = null;
  const settingsFile = files.find(
    (f) =>
      f.name === "logger_settings.json" &&
      f.webkitRelativePath.split("/").length === 2,
  );
  if (!settingsFile) {
    settingsIssue = "missing";
  } else {
    try {
      const parsed = JSON.parse(await settingsFile.text());
      if (!parsed?.adj_commit_hash) throw new Error("missing adj_commit_hash");
      settings = parsed;
    } catch {
      settingsIssue = "malformed";
    }
  }

  // Stage 2: build board → measurementIds map from data/<BOARD>/<id>.csv files.
  // webkitRelativePath format: folder/data/BOARD/measurement.csv (4 segments).
  // Runs regardless of settings outcome — this is what makes CSV-only mode work.
  // Deduped via Set: directory drops can yield the same relative path twice
  // (e.g. rotated/overlapping log files), which would otherwise show up as
  // duplicate rows in the series sidebar.
  const availableSeriesSets: Record<string, Set<string>> = {};
  for (const f of files) {
    const parts = f.webkitRelativePath.split("/");
    if (parts.length === 4 && parts[1] === "data" && f.name.endsWith(".csv")) {
      const boardName = parts[2];
      const measId = f.name.slice(0, -4);
      (availableSeriesSets[boardName] ??= new Set()).add(measId);
    }
  }
  const availableSeries: Record<string, string[]> = {};
  for (const [boardName, ids] of Object.entries(availableSeriesSets)) {
    availableSeries[boardName] = [...ids];
  }

  // Stage 3: fetch the ADJ archive snapshot, only possible when settings parsed
  // (adj_commit_hash lives there). Failure here never aborts the session load —
  // it's surfaced as an additional AdjStatus layered on the overall status.
  let adjData: AdjArchive | null = null;
  let adjStatus: AdjStatus | null = null;
  if (settings) {
    try {
      const adjResponse = await fetch(
        ADJ_ARCHIVE_URL(settings.adj_commit_hash),
      );
      if (!adjResponse.ok)
        throw new Error(`ADJ fetch failed: ${adjResponse.status}`);
      adjData = await adjResponse.json();
      adjStatus = { ok: true, message: null };
    } catch {
      adjStatus = {
        ok: false,
        message: `ADJ archive not found for commit ${settings.adj_commit_hash.slice(0, 7)} — signal names/units unavailable.`,
      };
    }
  }

  // Orders are optional session events. Their absence or malformed content
  // never changes the telemetry session status.
  let orders: LoggedOrder[] = [];
  const orderFile = files.find((f) => {
    const parts = f.webkitRelativePath.split("/");
    return f.name === "order.csv" && parts.length === 3 && parts[1] === "order";
  });
  if (orderFile) {
    try {
      orders = parseOrdersCsv(
        await orderFile.text(),
        settings?.time_unit ?? "ms",
        adjData,
        loggerVersion(settings),
      );
    } catch {
      /* Leave events empty when an optional order file cannot be read. */
    }
  }

  return {
    folderName,
    settings,
    adjData,
    availableSeries,
    files: new Map(files.map((f) => [f.webkitRelativePath, f])),
    orders,
    status: computeSessionStatus(settingsIssue, availableSeries, adjStatus),
  };
}
