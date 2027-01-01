import { beforeEach, describe, expect, it } from "vitest";
import {
  BOARDS,
  COMMANDS_CATALOG,
  createTestStore,
  seedStore,
  TELEMETRY_CATALOG,
} from "./helpers";

let store: ReturnType<typeof createTestStore>;

const item = (id: number) => ({ id, name: `item_${id}`, label: `Item ${id}` });

/** The same catalog after the ADJ gains a packet in BCU and a new board. */
const GROWN_TELEMETRY = {
  BCU: [...TELEMETRY_CATALOG.BCU, item(21)],
  PCU: TELEMETRY_CATALOG.PCU,
  LCU: [item(40)],
};
const GROWN_BOARDS = [...BOARDS, "LCU"];

/** Loads catalogs as useTransformedBoards does when they arrive. */
const load = (
  target: typeof store,
  telemetry: Record<string, ReturnType<typeof item>[]>,
  boards: string[],
) => {
  const s = target.getState();
  s.setTelemetryCatalog(telemetry);
  s.setCommandsCatalog(COMMANDS_CATALOG);
  s.setBoards(boards);
  s.initializeWorkspaceFilters();
  s.updateFiltersForCatalogs();
};

/** A new store with only what is saved, as after closing and opening the app. */
const restart = () => {
  const { workspaces, activeWorkspace, workspaceFilters, knownItems } =
    store.getState();
  const next = createTestStore();
  next.setState({ workspaces, activeWorkspace, workspaceFilters, knownItems });
  return next;
};

const telemetryOf = (target: typeof store, workspace = "workspace-1") =>
  target.getState().workspaceFilters[workspace].telemetry;

beforeEach(() => {
  store = createTestStore();
  seedStore(store);
  store.getState().updateFiltersForCatalogs();
});

describe("updateFiltersForCatalogs", () => {
  it("selects new packets and boards after a restart if everything was selected", () => {
    const reopened = restart();
    load(reopened, GROWN_TELEMETRY, GROWN_BOARDS);

    for (const workspace of ["workspace-1", "workspace-2", "workspace-3"])
      expect(telemetryOf(reopened, workspace)).toEqual({
        BCU: [10, 20, 21],
        PCU: [30],
        LCU: [40],
      });
  });

  it("adds new packets only to the boards that were whole", () => {
    store.getState().toggleCategoryFilter("telemetry", "PCU", false);
    const reopened = restart();
    load(reopened, GROWN_TELEMETRY, GROWN_BOARDS);

    expect(telemetryOf(reopened)).toEqual({ BCU: [10, 20, 21], PCU: [] });
  });

  it("keeps a selection made by hand", () => {
    store.getState().toggleItemFilter("telemetry", "BCU", 20);
    store.getState().toggleCategoryFilter("telemetry", "PCU", false);
    const reopened = restart();
    load(reopened, GROWN_TELEMETRY, GROWN_BOARDS);

    expect(telemetryOf(reopened)).toEqual({ BCU: [10], PCU: [] });
  });

  it("keeps the selection of a board while another ADJ doesn't have it", () => {
    store.getState().toggleItemFilter("telemetry", "BCU", 20);
    load(store, { PCU: TELEMETRY_CATALOG.PCU }, ["PCU"]);
    load(store, TELEMETRY_CATALOG, BOARDS);

    expect(telemetryOf(store)).toEqual({ BCU: [10], PCU: [30] });
  });

  it("leaves filters saved before the known items were as they are", () => {
    store.setState({ knownItems: { commands: {}, telemetry: {}, logs: {} } });
    load(store, GROWN_TELEMETRY, GROWN_BOARDS);

    expect(telemetryOf(store)).toEqual({ BCU: [10, 20], PCU: [30] });
  });

  it("ignores a catalog without boards, like the one of mock mode", () => {
    const before = store.getState();
    load(store, { MOCK: [item(99)] }, []);

    expect(store.getState().workspaceFilters).toEqual(before.workspaceFilters);
    expect(store.getState().knownItems).toEqual(before.knownItems);
  });
});
