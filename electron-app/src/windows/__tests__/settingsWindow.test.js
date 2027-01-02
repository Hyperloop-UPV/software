import { EventEmitter } from "node:events";
import fs from "fs";
import { beforeEach, expect, it, vi } from "vitest";
import { BrowserWindow, dialog } from "electron";
import { showSettingsWindow } from "../settingsWindow.js";

vi.mock("electron", () => ({
  app: { on: vi.fn(), removeListener: vi.fn() },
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
const parentWindow = () => ({
  on: vi.fn(),
  removeListener: vi.fn(),
  isDestroyed: () => false,
  webContents: { setIgnoreMenuShortcuts: vi.fn() },
});

beforeEach(() => {
  BrowserWindow.mock.results.at(-1)?.value.emit("closed");
  vi.clearAllMocks();
  vi.spyOn(fs, "existsSync").mockReturnValue(true);
});

it("opens Testing View's settings page over the window that asked", () => {
  const parent = parentWindow();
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

it("resolves once it is closed, and only then gives back the parent's shortcuts", async () => {
  const parent = parentWindow();
  const { setIgnoreMenuShortcuts } = parent.webContents;
  const onClosed = vi.fn();
  const closed = showSettingsWindow(parent).then(onClosed);
  await Promise.resolve();
  expect(onClosed).not.toHaveBeenCalled();
  expect(setIgnoreMenuShortcuts.mock.calls).toEqual([[true]]);

  lastWindow().emit("closed");
  await closed;
  expect(setIgnoreMenuShortcuts.mock.calls).toEqual([[true], [false]]);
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

it("says so when the build has no settings page, without blocking the window that asked", async () => {
  fs.existsSync.mockReturnValue(false);
  const parent = parentWindow();
  await showSettingsWindow(parent);
  expect(BrowserWindow).not.toHaveBeenCalled();
  expect(dialog.showErrorBox).toHaveBeenCalledOnce();
  expect(parent.webContents.setIgnoreMenuShortcuts).not.toHaveBeenCalled();
});
