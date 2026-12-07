import { beforeEach, expect, it, vi } from "vitest";
import { app } from "electron";
import {
  getBackendCachePath,
  getBackendWorkingDir,
  getAppPath,
} from "../paths.js";

vi.mock("electron", () => ({
  app: {
    isPackaged: false,
    getPath: vi.fn(() => "/user/data"),
  },
}));
beforeEach(() => {
  app.isPackaged = false;
});

it.each([
  [
    "linux",
    { HOME: "/users/me" },
    "/users/me/.cache/hyperloop-control-station",
  ],
  [
    "linux",
    { HOME: "/users/me", XDG_CACHE_HOME: "/custom/cache" },
    "/custom/cache/hyperloop-control-station",
  ],
  [
    "linux",
    { HOME: "/users/me", XDG_CACHE_HOME: "" },
    "/users/me/.cache/hyperloop-control-station",
  ],
  [
    "darwin",
    { HOME: "/Users/me", XDG_CACHE_HOME: "/ignored" },
    "/Users/me/Library/Caches/hyperloop-control-station",
  ],
  [
    "win32",
    { LocalAppData: "C:\\Users\\me\\AppData\\Local" },
    "C:\\Users\\me\\AppData\\Local\\hyperloop-control-station",
  ],
])("matches dirs::cache_dir on %s with %j", (platform, env, expected) => {
  expect(getBackendCachePath({ platform, env })).toBe(expected);
});

it("ignores a relative XDG cache path, like dirs::cache_dir", () => {
  expect(
    getBackendCachePath({
      platform: "linux",
      env: { HOME: "/users/me", XDG_CACHE_HOME: "cache" },
    }),
  ).toBe("/users/me/.cache/hyperloop-control-station");
});

it("reports a missing cache environment rather than guessing an Electron directory", () => {
  expect(() => getBackendCachePath({ platform: "linux", env: {} })).toThrow(
    "not configured",
  );
});

it("runs the backend in the folder of the user config", () => {
  expect(getBackendWorkingDir()).toBe(getAppPath());
  app.isPackaged = true;
  expect(getBackendWorkingDir()).toBe("/user/data/configs");
});
