// Which part of the store is saved, and how a window takes in what another
// one saved. Everything is shared but the active workspace and the layout of
// the page, which each window keeps as it has them.

import { isPlainObject, mapValues } from "lodash";
import type { Store } from "./store";

const SAVED_FIELDS = [
  // Charts
  "charts",

  // Workspaces
  "workspaces",
  "activeWorkspace",

  // User preferences
  "colorScheme",
  "isDarkMode",
  "testingPage",

  // Workspace UI state
  "workspaceFilters",
  "knownItems",
] as const satisfies (keyof Store)[];

export type SavedState = Pick<Store, (typeof SAVED_FIELDS)[number]>;

/** The part of the store that is saved. */
export const pickSaved = (state: SavedState): SavedState =>
  Object.fromEntries(
    SAVED_FIELDS.map((field) => [field, state[field]]),
  ) as SavedState;

type Fields = Record<string, unknown>;

/** The item of `list` that `item` is a new version of. */
const findPrevious = (list: unknown[], item: unknown, index: number) => {
  const id = (item as Fields | null)?.id;
  return id === undefined
    ? list[index]
    : list.find((previous) => (previous as Fields | null)?.id === id);
};

/**
 * `next`, with the parts that are equal in `current` taken from it. A chart
 * loses its history when its series are another object, even an equal one.
 */
export function reuseEqual<T>(current: T, next: T): T {
  if (Array.isArray(current) && Array.isArray(next)) {
    const items = next.map((item, index) =>
      reuseEqual(findPrevious(current, item, index), item),
    );
    const isEqual =
      items.length === current.length &&
      items.every((item, index) => item === current[index]);
    return isEqual ? current : (items as T);
  }

  if (isPlainObject(current) && isPlainObject(next)) {
    const previous = current as Fields;
    const fields = mapValues(next as Fields, (value, key) =>
      reuseEqual(previous[key], value),
    );
    // JSON drops the undefined fields, so they don't make a difference
    const isEqual = Object.keys({ ...previous, ...fields }).every(
      (key) => fields[key] === previous[key],
    );
    return isEqual ? current : (fields as T);
  }

  return next;
}

/** The state of a window after another one saves `received`. */
export function receiveSaved(
  current: SavedState,
  received: SavedState,
): SavedState {
  const shared = reuseEqual(pickSaved(current), received);
  const { workspaces } = shared;
  return {
    ...shared,
    testingPage: current.testingPage,
    // It may have been edited, or deleted, in the other window
    activeWorkspace:
      workspaces.find(({ id }) => id === current.activeWorkspace?.id) ??
      workspaces[0] ??
      null,
  };
}
