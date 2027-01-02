import { beforeEach, describe, expect, it } from "vitest";
import {
  createTestStore,
  seedStore,
} from "../../features/filtering/store/__tests__/helpers";
import { pickSaved, receiveSaved, reuseEqual } from "../savedState";

/** What `store` saves, as another window reads it. */
const savedBy = (store: ReturnType<typeof createTestStore>) =>
  JSON.parse(JSON.stringify(pickSaved(store.getState())));

let mine: ReturnType<typeof createTestStore>;
let other: ReturnType<typeof createTestStore>;

const receive = () =>
  mine.setState(receiveSaved(mine.getState(), savedBy(other)));

beforeEach(() => {
  mine = createTestStore();
  seedStore(mine);
  other = createTestStore();
  other.setState(savedBy(mine));
});

describe("receiveSaved", () => {
  it("takes in a workspace added in another window, without switching to it", () => {
    other.getState().addWorkspace("Brakes", "");
    receive();

    expect(mine.getState().workspaces.map((w) => w.name)).toContain("Brakes");
    expect(mine.getState().activeWorkspace?.id).toBe("workspace-1");
  });

  it("takes in the edits of its active workspace", () => {
    other.getState().updateWorkspace("workspace-1", "Levitation", "");
    other.getState().addKeyBinding(1, "O", {});
    receive();

    expect(mine.getState().activeWorkspace?.name).toBe("Levitation");
    expect(mine.getState().getCommandIdsByKey("O")).toEqual([1]);
  });

  it("switches to another workspace when its active one is deleted", () => {
    other.getState().removeWorkspace("workspace-1");
    receive();

    expect(mine.getState().activeWorkspace?.id).toBe("workspace-2");
  });

  it("has no active workspace when the last one is deleted", () => {
    for (const { id } of other.getState().workspaces)
      other.getState().removeWorkspace(id);
    receive();

    expect(mine.getState().activeWorkspace).toBeNull();
  });

  it("keeps the layout of its page and takes in the theme", () => {
    other.getState().setTestingColumns(2);
    other.getState().setIsDarkMode(true);
    receive();

    expect(mine.getState().testingPage.columns).toBe(1);
    expect(mine.getState().isDarkMode).toBe(true);
  });

  it("keeps the charts that didn't change, so they don't lose their history", () => {
    const id = mine.getState().addChart("workspace-1");
    const series = { packetId: 10, variable: "speed", enumOptions: undefined };
    mine.getState().addSeriesToChart("workspace-1", id, series);
    other.setState(savedBy(mine));
    const [chart] = mine.getState().charts["workspace-1"];

    // The new chart goes first, so the old one changes its position
    other.getState().addChart("workspace-1");
    other.getState().reorderCharts("workspace-1", 1, 0);
    receive();

    expect(mine.getState().charts["workspace-1"]).toHaveLength(2);
    expect(mine.getState().charts["workspace-1"][1]).toBe(chart);
  });
});

describe("reuseEqual", () => {
  it("returns the current value when nothing changed", () => {
    const current = { a: [1, 2], b: { c: [{ id: "x", n: 1 }] } };
    expect(reuseEqual(current, structuredClone(current))).toBe(current);
  });

  it("sees removed fields and items", () => {
    expect(reuseEqual({ a: 1, b: 2 } as object, { a: 1 })).toEqual({ a: 1 });
    expect(reuseEqual([1, 2], [1])).toEqual([1]);
    expect(reuseEqual<unknown>([1], null)).toBeNull();
  });
});
