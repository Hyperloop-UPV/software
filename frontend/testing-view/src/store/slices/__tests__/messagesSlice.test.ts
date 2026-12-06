import { beforeEach, describe, expect, it } from "vitest";
import { create } from "zustand";
import { createChartsSlice } from "../../../features/charts/store/chartsSlice";
import { createFilteringSlice } from "../../../features/filtering/store/filteringSlice";
import { createRightSidebarSlice } from "../../../features/workspace/store/rightSidebarSlice";
import { createWorkspacesSlice } from "../../../features/workspace/store/workspacesSlice";
import type { Message } from "../../../types/data/message";
import type { ProtectionUpdate } from "../../../types/data/protection";
import type { Store } from "../../store";
import { createAppSlice } from "../appSlice";
import { createCatalogSlice } from "../catalogSlice";
import { createConnectionsSlice } from "../connectionsSlice";
import { createMessagesSlice } from "../messagesSlice";
import { createTelemetrySlice } from "../telemetrySlice";

const createTestStore = () =>
  create<Store>()((...a) => ({
    ...createAppSlice(...a),
    ...createCatalogSlice(...a),
    ...createWorkspacesSlice(...a),
    ...createTelemetrySlice(...a),
    ...createRightSidebarSlice(...a),
    ...createConnectionsSlice(...a),
    ...createMessagesSlice(...a),
    ...createChartsSlice(...a),
    ...createFilteringSlice(...a),
  }));

/** Protection number `position` (1-7) of the measurement `measurementId`. */
const protection = (
  position: number,
  measurementId: number,
  value: ProtectionUpdate["value"] = 105.5,
): ProtectionUpdate => ({
  id: (position << 13) | measurementId,
  value,
  timestamp: {
    hour: 12,
    minute: 30,
    second: 6,
    day: 24,
    month: 11,
    year: 2026,
  },
});

const MESSAGE: Message = {
  id: "message-1",
  kind: "info",
  board: "LCU",
  name: "Example",
  payload: "Example message",
  timestamp: {
    second: 0,
    minute: 0,
    hour: 12,
    day: 1,
    month: 1,
    year: 2026,
  },
};

let store: ReturnType<typeof createTestStore>;

beforeEach(() => {
  store = createTestStore();
});

describe("addProtection", () => {
  it("activates the measurement in the low 13 bits of the protection id", () => {
    store.getState().addProtection(protection(1, 3000));

    expect(Object.keys(store.getState().activeProtections)).toEqual(["3000"]);
    expect(store.getState().activeProtections[3000].id).toBe(11192);
  });

  it("keeps the last protection when several protections of one measurement trigger", () => {
    store.getState().addProtection(protection(1, 3000, 105.5));
    store.getState().addProtection(protection(2, 3000, 5));

    expect(Object.keys(store.getState().activeProtections)).toEqual(["3000"]);
    expect(store.getState().activeProtections[3000].value).toBe(5);
  });

  it("keeps the protections of different measurements apart", () => {
    store.getState().addProtection(protection(1, 3000));
    store.getState().addProtection(protection(1, 3001));

    expect(Object.keys(store.getState().activeProtections)).toEqual([
      "3000",
      "3001",
    ]);
  });

  it("does not add messages", () => {
    store.getState().addProtection(protection(1, 3000));

    expect(store.getState().messages).toEqual([]);
  });
});

describe("clearMessages", () => {
  it("clears the messages and the active protections", () => {
    store.getState().addMessage(MESSAGE);
    store.getState().addProtection(protection(1, 3000));

    store.getState().clearMessages();

    expect(store.getState().messages).toEqual([]);
    expect(store.getState().activeProtections).toEqual({});
  });
});
