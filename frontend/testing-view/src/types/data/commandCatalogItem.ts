import type { CatalogItem, Item } from "../common/item";
import type { Variable } from "./telemetryCatalogItem";

/**
 * Protection of a command param: when it triggers and how serious it is.
 */
export type Protection = {
  id: number;
  type:
    | { type: "above"; limit: number }
    | { type: "below"; limit: number }
    | { type: "equal"; target: number }
    | { type: "not_equal"; target: number }
    | { type: "range"; min: number; max: number };
  severity: "fault" | "warning";
  /** Optional duration, like "200ms" */
  time?: string;
};

/**
 * Params of a command: same as a telemetry variable, plus its protections.
 */
export type CommandParameter = Variable & {
  protections: Protection[];
};

/**
 * Definition of a command packet as it arrives from the backend.
 */
export type RawOrder = Item & {
  type: string;
  measurements: CommandParameter[];
};

/**
 * Definition of a command catalog item as it arrives from the backend and my label.
 */
export type CommandCatalogItem = CatalogItem & RawOrder;
