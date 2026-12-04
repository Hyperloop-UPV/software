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
  DetailedPayload,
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

/**
 * Value that triggered a protection: numbers with at most 2 decimals, like the
 * telemetry panel (2 significant digits when smaller), booleans and enums as they are.
 */
export const formatMeasuredValue = (value: unknown): string => {
  if (typeof value !== "number" || Number.isInteger(value))
    return String(value);
  const rounded =
    Math.abs(value) < 0.01 ? value.toPrecision(2) : value.toFixed(2);
  return String(Number(rounded));
};

/** Limit of a protection, without the float noise a board may add (0.30000001 is 0.3). */
const formatLimit = (value: unknown): string =>
  typeof value === "number"
    ? String(Number(value.toPrecision(6)))
    : String(value);

/** Text of a protection condition, like "outside 0 to 50" or "above 40". */
export const describeCondition = (condition: Protection["type"]) => {
  switch (condition.type) {
    case "above":
      return `above ${formatLimit(condition.limit)}`;
    case "below":
      return `below ${formatLimit(condition.limit)}`;
    case "equal":
      return `equal to ${formatLimit(condition.target)}`;
    case "not_equal":
      return `not equal to ${formatLimit(condition.target)}`;
    case "range":
      return `outside ${formatLimit(condition.min)} to ${formatLimit(condition.max)}`;
  }
};

/**
 * Detail of a protection a board sends on `message/update`: the value and its
 * limits, like "Value: 27.5 (Limit: 25)". The kind of condition is shown apart.
 */
export const describeProtectionPayload = (payload: DetailedPayload): string => {
  switch (payload.kind) {
    case "UPPER_BOUND":
    case "LOWER_BOUND":
      return `Value: ${formatMeasuredValue(payload.data.value)} (Limit: ${formatLimit(payload.data.bound)})`;
    case "OUT_OF_BOUNDS":
      return `Value: ${formatMeasuredValue(payload.data.value)} (Bounds: [${formatLimit(payload.data.bounds[0])}, ${formatLimit(payload.data.bounds[1])}])`;
    case "EQUALS":
      return `Value: ${formatMeasuredValue(payload.data.value)}`;
    case "NOT_EQUALS":
      return `Value: ${formatMeasuredValue(payload.data.value)} (Expected: ${formatLimit(payload.data.want)})`;
    case "TIME_ACCUMULATION":
      return `Value: ${formatMeasuredValue(payload.data.value)} (Limit: ${formatLimit(payload.data.bound)} for ${formatLimit(payload.data.timelimit)} s)`;
    case "ERROR_HANDLER":
    case "WARNING":
      return payload.data;
    default:
      // A condition this frontend doesn't know yet
      return JSON.stringify((payload as { data?: unknown }).data ?? payload);
  }
};

/**
 * Category of a message from `message/update`.\
 * Boards also send protections there, with the triggered condition as payload.
 * Warnings only carry a text, so they're shown as messages.
 */
export const messageCategory = (
  message: MessagePacket,
): MessagePacket["category"] =>
  typeof message.payload === "object" &&
  message.payload !== null &&
  message.payload.kind !== "WARNING"
    ? "protection"
    : "message";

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

  const detail = protection
    ? ` (${describeCondition(protection.type)}${protection.time ? ` for ${protection.time}` : ""})`
    : // Without its definition all there is to show is which one it is.
      // The high 3 bits of the id are its position among the protections of the measurement
      `\nNot in the ADJ: protection ${update.id >> 13} of measurement ${measurementId}`;

  return {
    kind: protection?.severity ?? "fault",
    board: watched?.board ?? "Unknown",
    name:
      watched?.variable.name ?? protection?.name ?? `Protection ${update.id}`,
    payload: `Value: ${formatMeasuredValue(update.value)}${detail}`,
    timestamp: update.timestamp,
  };
};

/**
 * Message for one the backend itself produced (`backend/message`).\
 * It has no name apart from its text, so the text is also its title.
 */
export const backendMessageToMessage = (
  message: BackendMessage,
): MessagePacket => ({
  kind: message.kind,
  board: message.board ?? "Backend",
  name: message.text,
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
