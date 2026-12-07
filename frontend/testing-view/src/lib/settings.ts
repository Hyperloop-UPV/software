import { cloneDeep, set, unset } from "lodash";
import type { ConfigData, ConfigValue } from "../types/common/config";
import type { SettingField } from "../types/common/settings";

/**
 * Why the text of a number field is not valid, or null if it is. Empty
 * text is valid: the field is left out of config.json and the backend
 * uses its default. Otherwise it must be a whole number of at least `min`.
 */
export function numberFieldError(
  text: string,
  field: SettingField,
): string | null {
  const trimmed = text.trim();
  if (trimmed === "") return null;
  if (!/^\d+$/.test(trimmed))
    return "Enter a whole number, or leave it empty for the default.";
  const value = Number(trimmed);
  if (!Number.isSafeInteger(value)) return "Too large.";
  const min = field.min ?? 0;
  if (value < min) return `Must be at least ${min}.`;
  return null;
}

/**
 * A copy of `config` with `path` set to `value`, or without `path` when
 * `value` is undefined (the backend then uses its default).
 */
export function withConfigValue(
  config: ConfigData,
  path: string,
  value: ConfigValue | undefined,
): ConfigData {
  const next = cloneDeep(config);
  if (value === undefined) unset(next, path);
  else set(next, path, value);
  return next;
}

/**
 * The boards the board checkboxes offer: the ADJ's, plus any board
 * config.json names that the ADJ does not (so it can be unchecked),
 * sorted. `unknown` lists the latter: the backend refuses to start with
 * them.
 */
export function boardOptions(
  adjBoards: readonly string[],
  configured: readonly string[],
): { options: string[]; unknown: string[] } {
  const known = new Set(adjBoards);
  const unknown =
    adjBoards.length === 0
      ? []
      : configured.filter((board) => !known.has(board));
  const options = [...new Set([...adjBoards, ...configured])].sort((a, b) =>
    a.localeCompare(b),
  );
  return { options, unknown };
}
