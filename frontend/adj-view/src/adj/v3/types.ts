// Types for an ADJ v3 archive fetched from GitHub Pages. Only what differs from
// v2 is declared here; packets and sockets keep the v2 shape.
//
// v3 changes (adj repo, .github/workflows/scripts/adj-tester/schema/):
// - A measurement's `id` is a number (0-8191) and its old text id is now `alias`.
//   Packets still list their variables by that text, i.e. by alias.
// - Measurements can define up to 7 `protections`, whose types are declared in
//   general_info.protectionTypes.
// - Boards have a `mac`.
import type { AdjArchiveV2, AdjBoardGroup, AdjBoardInfo } from "../v2/types";

export interface AdjProtection {
  // A key of general_info.protectionTypes (e.g. "Above", "Range").
  type: string;
  // One bound, or [min, max] for range types.
  value: number[];
  // true (the default) raises a fault, false a warning.
  fault?: boolean;
  // How long the value must stay out of bounds before it triggers (e.g. "250ms").
  time?: string;
}

export interface AdjProtectionType {
  range?: boolean;
  // `{}` stands for the bound(s) and `%` for the measured value.
  text: string;
  // Used instead of `text` by protections with a `time`; there `%` is that time.
  textTime?: string;
}

export interface AdjMeasurementV3 {
  // Boards not migrated yet still carry a v2 measurement: text id, no alias.
  id: number | string;
  alias?: string;
  name: string;
  type: string;
  podUnits?: string;
  displayUnits?: string;
  enumValues?: string[];
  protections?: AdjProtection[];
}

export interface AdjBoardInfoV3 extends AdjBoardInfo {
  mac?: string;
}

export interface AdjArchiveV3 {
  boards: Record<string, AdjBoardGroup>;
  general_info: AdjArchiveV2["general_info"] & {
    adj_version: number;
    protectionTypes?: Record<string, AdjProtectionType>;
  };
}
