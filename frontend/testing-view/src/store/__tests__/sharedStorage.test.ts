import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSharedStorage } from "../sharedStorage";

type State = { workspaces: string[] };

const KEY = "key";
const setItem = vi.fn();
const onSaved = vi.fn();
let emit: (event: { key: string; newValue: string | null }) => void;

beforeEach(() => {
  vi.stubGlobal("localStorage", { setItem, getItem: () => null });
  vi.stubGlobal("window", {
    addEventListener: (_type: string, listener: typeof emit) => {
      emit = listener;
    },
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

const message = (state: State) => JSON.stringify({ state, version: 1 });

describe("createSharedStorage", () => {
  it("saves only when a field changed", () => {
    const { storage } = createSharedStorage<State>(onSaved);
    const workspaces = ["a"];

    storage.setItem(KEY, { state: { workspaces }, version: 1 });
    // What every telemetry update does
    storage.setItem(KEY, { state: { workspaces }, version: 1 });
    expect(setItem).toHaveBeenCalledOnce();
    expect(onSaved).toHaveBeenCalledOnce();

    storage.setItem(KEY, { state: { workspaces: ["a", "b"] }, version: 1 });
    expect(setItem).toHaveBeenCalledTimes(2);
  });

  it("doesn't save back what another window saved", () => {
    const { storage, onReceived } = createSharedStorage<State>(onSaved);
    let state: State = { workspaces: [] };
    onReceived(KEY, (received) => {
      state = received;
      storage.setItem(KEY, { state, version: 1 });
    });

    emit({ key: KEY, newValue: message({ workspaces: ["theirs"] }) });
    storage.setItem(KEY, { state: { ...state }, version: 1 });

    expect(state.workspaces).toEqual(["theirs"]);
    expect(setItem).not.toHaveBeenCalled();
  });

  it("ignores other keys and a cleared storage", () => {
    const { onReceived } = createSharedStorage<State>(onSaved);
    const receive = vi.fn();
    onReceived(KEY, receive);

    emit({ key: "other", newValue: message({ workspaces: [] }) });
    emit({ key: KEY, newValue: null });

    expect(receive).not.toHaveBeenCalled();
  });
});
