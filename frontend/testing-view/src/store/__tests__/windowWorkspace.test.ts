import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getWindowWorkspace, setWindowWorkspace } from "../windowWorkspace";

const routerState = { key: "default" };
const replaceState = vi.fn();

const openAt = (href: string) =>
  vi.stubGlobal("window", {
    location: new URL(href),
    history: { state: routerState, replaceState },
  });

beforeEach(() => openAt("file:///app/index.html?workspace=w-1#/logs"));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("windowWorkspace", () => {
  it("reads the workspace the window was opened with", () => {
    expect(getWindowWorkspace()).toBe("w-1");
    openAt("file:///app/index.html#/");
    expect(getWindowWorkspace()).toBeNull();
  });

  it("changes only the workspace, not the page or the router's state", () => {
    setWindowWorkspace("w 2");
    const [state, , url] = replaceState.mock.calls[0];
    expect(String(url)).toBe("file:///app/index.html?workspace=w+2#/logs");
    expect(state).toBe(routerState);
  });

  it("forgets it when there is no active workspace", () => {
    setWindowWorkspace(undefined);
    expect(String(replaceState.mock.calls[0][2])).toBe(
      "file:///app/index.html#/logs",
    );
  });
});
