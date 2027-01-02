import { EventEmitter } from "node:events";
import fs from "fs";
import { beforeEach, expect, it, vi } from "vitest";
import { BrowserWindow, dialog } from "electron";
import { showSettingsWindow } from "../settingsWindow.js";

vi.mock("electron", () => ({
  screen: {
    getPrimaryDisplay: () => ({ workAreaSize: { width: 1920, height: 1080 } }),
  },
  dialog: { showErrorBox: vi.fn() },
  BrowserWindow: vi.fn(function () {
    const window = new EventEmitter();
    window.removeMenu = vi.fn();
    window.loadFile = vi.fn(async () => {});
    window.isDestroyed = () => false;
    window.focus = vi.fn();
    return window;
  }),
}));
vi.mock("../../utils/logger.js", () => ({
  logger: { electron: { error: vi.fn() } },
}));
vi.mock("../../utils/paths.js", () => ({ getAppPath: () => "/app" }));

const PAGE = "/app/renderer/testing-view/settings.html";
const lastWindow = () => BrowserWindow.mock.results.at(-1).value;

beforeEach(() => {
  BrowserWindow.mock.results.at(-1)?.value.emit("closed");
  vi.clearAllMocks();
  vi.spyOn(fs, "existsSync").mockReturnValue(true);
});

it("opens Testing View's settings page over the window that asked", () => {
  const parent = {};
  showSettingsWindow(parent, "control-station/CAR");
  expect(BrowserWindow.mock.calls[0][0]).toMatchObject({
    parent,
    modal: true,
    webPreferences: {
      preload: "/app/preload.js",
      contextIsolation: true,
      nodeIntegration: false,
    },
  });
  expect(lastWindow().loadFile).toHaveBeenCalledWith(PAGE, {
    query: { branch: "control-station/CAR" },
  });
  expect(lastWindow().removeMenu).toHaveBeenCalledOnce();
});

it("focuses the window that is already open, and opens another once closed", () => {
  showSettingsWindow(null);
  const window = lastWindow();
  showSettingsWindow(null);
  expect(BrowserWindow).toHaveBeenCalledOnce();
  expect(window.focus).toHaveBeenCalledOnce();

  window.emit("closed");
  showSettingsWindow(null);
  expect(BrowserWindow).toHaveBeenCalledTimes(2);
});

it("says so when the build has no settings page", () => {
  fs.existsSync.mockReturnValue(false);
  showSettingsWindow(null);
  expect(BrowserWindow).not.toHaveBeenCalled();
  expect(dialog.showErrorBox).toHaveBeenCalledOnce();
});
