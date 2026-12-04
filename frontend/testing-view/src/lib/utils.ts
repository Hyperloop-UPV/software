import type { VariableValue } from "@hyperloopupv/frontend-kit/core";
import { ACRONYMS } from "../constants/acronyms";
export { getTypeBadgeClass } from "@hyperloopupv/frontend-kit/lib";
import type {
  FilterScope,
  TabFilter,
  WorkspaceFilters,
} from "../features/filtering/types/filters";
import { DEFAULT_WORKSPACES } from "../features/workspace/constants/defaultWorkspaces";
import type { CatalogItem } from "../types/common/item";
import type { BoardName } from "../types/data/board";
import type { Protection } from "../types/data/commandCatalogItem";
import type {
  BackendMessage,
  MessagePacket,
  MessageTimestamp,
} from "../types/data/message";
import type {
  ProtectionDefinition,
  ProtectionUpdate,
} from "../types/data/protection";
import type { TelemetryCatalogItem } from "../types/data/telemetryCatalogItem";
import type { TelemetryData } from "../types/telemetry/telemetry";

type InitialFilters = Record<FilterScope, TabFilter>;

export const generateInitialFilters = (
  filters: InitialFilters,
): Record<string, WorkspaceFilters> => {
  return DEFAULT_WORKSPACES.reduce(
    (acc, workspace) => {
      acc[workspace.id] = {
        commands: filters.commands,
        telemetry: filters.telemetry,
        logs: filters.logs,
      };
      return acc;
    },
    {} as Record<string, WorkspaceFilters>,
  );
};

export const createEmptyFilter = (boards: BoardName[]): TabFilter => {
  return boards.reduce((acc, category) => {
    acc[category] = [];
    return acc;
  }, {} as TabFilter);
};

export const createFullFilter = (
  dataSource: Record<BoardName, CatalogItem[]>,
  boards: BoardName[],
): TabFilter => {
  return boards.reduce((acc, category) => {
    acc[category] = dataSource[category]?.map((item) => item.id) || [];
    return acc;
  }, {} as TabFilter);
};

export const formatName = (name: string): string => {
  const withoutParentheses = name.replace(/[()]/g, "");

  // Remove common board prefixes
  const withoutPrefix = withoutParentheses.replace(
    /(bcu|pcu|lcu|hvscu_cabinet|hvscu|bmsl|vcu)_/,
    "",
  );

  // Split by underscore and capitalize each word
  const words = withoutPrefix.split(/[_ ]+/);

  const formatted = words
    .map((word) => {
      const upperWord = word.toUpperCase();
      // Check if word is an acronym
      if (ACRONYMS.includes(upperWord as (typeof ACRONYMS)[number])) {
        return upperWord;
      }

      // Capitalize first letter, lowercase the rest
      return word.charAt(0).toUpperCase() + word.slice(1).toLowerCase();
    })
    .join(" ");

  return formatted;
};

// Map logs to telemetry since they share the same catalog
export const getCatalogKey = (scope: FilterScope) => {
  if (scope === "commands") return "commandsCatalog";
  if (scope === "telemetry" || scope === "logs") return "telemetryCatalog";
  return null;
};

// Function for formatting the timestamp in messages
export const formatTimestamp = (ts: MessageTimestamp) => {
  if (!ts) return "00:00:00";
  return `${ts.hour.toString().padStart(2, "0")}:${ts.minute.toString().padStart(2, "0")}:${ts.second.toString().padStart(2, "0")}`;
};

export const canAddSeriesToChart = (
  chartSeries: { enumOptions?: string[] }[],
  incomingIsEnum: boolean,
): boolean => {
  const chartHasEnum = chartSeries.some(
    (s) => (s.enumOptions?.length ?? 0) > 0,
  );
  if (incomingIsEnum && chartSeries.length > 0) return false;
  if (!incomingIsEnum && chartHasEnum) return false;
  return true;
};

export const formatVariableValue = (
  m: VariableValue | null | undefined,
  enumOptions?: string[],
): string => {
  if (m == null) return "—";
  if (enumOptions?.length) {
    return typeof m === "string" ? m : (enumOptions[m as number] ?? String(m));
  }
  if (typeof m === "boolean") return m ? "1" : "0";
  if (typeof m === "object" && "last" in m) return m.last.toFixed(2);
  if (typeof m === "number") return m.toFixed(2);
  return String(m);
};

export const detectExtraBoards = (
  activeFilters: TabFilter | undefined,
  boards: BoardName[],
) =>
  Object.keys(activeFilters || {}).filter(
    (key) => !boards.includes(key),
  ) as BoardName[];

/** Text of a protection condition, like "outside 0 to 50" or "above 40". */
export const describeCondition = (condition: Protection["type"]) => {
  switch (condition.type) {
    case "above":
      return `above ${condition.limit}`;
    case "below":
      return `below ${condition.limit}`;
    case "equal":
      return `equal to ${condition.target}`;
    case "not_equal":
      return `not equal to ${condition.target}`;
    case "range":
      return `outside ${condition.min} to ${condition.max}`;
  }
};

/**
 * Message for a protection that triggered.\
 * `protection/update` only brings the protection id and the measured value:
 * its severity and condition come from the protections catalog,
 * and its board and measurement from the telemetry catalog.
 */
export const protectionToMessage = (
  update: ProtectionUpdate,
  protections: ProtectionDefinition[],
  telemetryCatalog: Record<BoardName, CatalogItem[]>,
): MessagePacket => {
  const protection = protections.find((p) => p.id === update.id);

  // The low 13 bits of a protection id are the id of the measurement it watches
  const measurementId = update.id & 0x1fff;
  const watched = Object.entries(telemetryCatalog)
    .flatMap(([board, items]) =>
      (items as TelemetryCatalogItem[]).flatMap((item) =>
        item.measurements.map((variable) => ({ board, variable })),
      ),
    )
    .find(({ variable }) => variable.id === measurementId);

  const condition = protection
    ? ` ${describeCondition(protection.type)}${protection.time ? ` for ${protection.time}` : ""}`
    : "";

  return {
    kind: protection?.severity ?? "fault",
    board: watched?.board ?? "Unknown",
    name:
      watched?.variable.name ?? protection?.name ?? `Protection ${update.id}`,
    payload: `Value ${update.value}${condition}`,
    timestamp: update.timestamp,
  };
};

/** Message for one the backend itself produced (`backend/message`). */
export const backendMessageToMessage = (
  message: BackendMessage,
): MessagePacket => ({
  kind: message.kind,
  board: message.board ?? "Backend",
  name: "Backend",
  payload: message.text,
  timestamp: message.timestamp,
});

/** Alias of each measurement by its numeric ADJ id, across every board. */
export const getMeasurementAliases = (
  telemetryCatalog: Record<BoardName, CatalogItem[]>,
) =>
  new Map(
    Object.values(telemetryCatalog).flatMap((items) =>
      (items as TelemetryCatalogItem[]).flatMap((item) =>
        item.measurements.map(
          (variable) => [variable.id, variable.alias] as const,
        ),
      ),
    ),
  );

/**
 * Keys the measurements of `podData/update` by alias, as the app identifies them.\
 * The backend keys them by their numeric ADJ id. Ids missing from the catalog keep their key.
 */
export const keyMeasurementsByAlias = (
  data: TelemetryData,
  aliases: Map<number, string>,
): TelemetryData =>
  Object.fromEntries(
    Object.entries(data).map(([packetId, packet]) => [
      packetId,
      {
        ...packet,
        measurementUpdates: Object.fromEntries(
          Object.entries(packet.measurementUpdates).map(([id, value]) => [
            aliases.get(Number(id)) ?? id,
            value,
          ]),
        ),
      },
    ]),
  );
