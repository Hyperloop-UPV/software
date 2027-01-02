// Version dispatch for ADJ archives. Each ADJ format version lives in its own
// `vN/` folder; this module is the only place that knows which versions exist.
import { summarizeV2 } from "./v2/summary";
import type { AdjArchiveV2 } from "./v2/types";
import { summarizeV3 } from "./v3/summary";
import type { AdjArchiveV3 } from "./v3/types";

// Archives published before versioning was introduced carry no version.
const DEFAULT_ADJ_VERSION = 2;

// Keep in sync with the `case`s in parseAdj — shown to the user when an
// archive's version isn't one of these.
export const SUPPORTED_ADJ_VERSIONS: readonly number[] = [2, 3];

export type LoadedAdj = { version: 2; data: AdjArchiveV2 } | { version: 3; data: AdjArchiveV3 };

// An archive with a well-formed but unknown version is a normal outcome (the
// ADJ format moved on before the viewer did), not a load error.
export type ParsedAdj =
  | { supported: true; adj: LoadedAdj }
  | { supported: false; version: number };

export interface AdjSummary {
  boards: number;
  measurements: number;
  packets: number;
}

// Compile-time exhaustiveness check: adding a member to LoadedAdj makes every
// switch that forgets to handle it fail to type-check here.
export function assertNever(adj: never): never {
  throw new Error(`Unhandled ADJ version: ${JSON.stringify((adj as LoadedAdj).version)}`);
}

// The ADJ declares its version in general_info.json (`adj_version`). A top-level
// `version` key is accepted too and wins if both are present.
export function detectAdjVersion(raw: unknown): number {
  const archive = raw as { version?: unknown; general_info?: { adj_version?: unknown } } | null;
  const version = archive?.version ?? archive?.general_info?.adj_version;
  if (version === undefined || version === null) return DEFAULT_ADJ_VERSION;
  const parsed = typeof version === "number" ? version : Number(version);
  if (typeof version === "boolean" || version === "" || !Number.isInteger(parsed)) {
    throw new Error(`Invalid ADJ version: ${JSON.stringify(version)}`);
  }
  return parsed;
}

export function parseAdj(raw: unknown): ParsedAdj {
  const version = detectAdjVersion(raw);
  switch (version) {
    case 2:
      return { supported: true, adj: { version: 2, data: raw as AdjArchiveV2 } };
    case 3:
      return { supported: true, adj: { version: 3, data: raw as AdjArchiveV3 } };
    default:
      return { supported: false, version };
  }
}

export function summarizeAdj(adj: LoadedAdj): AdjSummary {
  switch (adj.version) {
    case 2:
      return summarizeV2(adj.data);
    case 3:
      return summarizeV3(adj.data);
    default:
      return assertNever(adj);
  }
}
