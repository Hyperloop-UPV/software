import path from "path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ELECTRON_APP_ROOT } from "./helpers.js";

vi.mock("electron", () => ({
  app: {
    isPackaged: false,
    getAppPath: vi.fn().mockReturnValue("/mock/packaged/app"),
    getPath: vi.fn().mockReturnValue("/mock/userData"),
  },
}));

const { app } = await import("electron");
const { getUserConfigPath } = await import("../paths.js");

beforeEach(() => {
  vi.clearAllMocks();
  app.isPackaged = false;
  vi.stubEnv("CONTROL_STATION_CONFIG", undefined);
});
afterEach(() => vi.unstubAllEnvs());

describe("getUserConfigPath", () => {
  it("dev: returns config.json in electron-app root", () => {
    expect(getUserConfigPath()).toBe(
      path.join(ELECTRON_APP_ROOT, "config.json"),
    );
  });

  it("dev: returns the one of the e2e tests, and only in dev", () => {
    vi.stubEnv("CONTROL_STATION_CONFIG", "/tmp/profile/config.json");
    expect(getUserConfigPath()).toBe("/tmp/profile/config.json");

    app.isPackaged = true;
    expect(getUserConfigPath()).not.toContain("profile");
  });

  it("prod: returns config.json under userData/configs/", () => {
    app.isPackaged = true;
    app.getPath.mockReturnValue("/mock/userData");

    expect(getUserConfigPath()).toBe(
      path.join("/mock/userData", "configs", "config.json"),
    );
    expect(app.getPath).toHaveBeenCalledWith("userData");
  });
});
