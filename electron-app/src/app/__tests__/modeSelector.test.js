import { EventEmitter } from "node:events";
import fs from "fs";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { BrowserWindow, ipcMain, screen } from "electron";
import { fitToContent, openMode, showModeSelector } from "../modeSelector.js";
import { startBackend } from "../../processes/backend.js";
import { startBlcuProgramming } from "../../processes/blcuProgramming.js";
import { createLogWindow, createWindow } from "../../windows/index.js";
import { loadView } from "../../windows/mainWindow.js";

vi.mock("electron", async () => {
  const { EventEmitter } = await import("node:events");
  return {
    app: { quit: vi.fn() },
    BrowserWindow: vi.fn(),
    ipcMain: new EventEmitter(),
    screen: { getDisplayMatching: vi.fn() },
  };
});
vi.mock("../../processes/backend.js", () => ({
  startBackend: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../../processes/blcuProgramming.js", () => ({
  startBlcuProgramming: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../../utils/logger.js", () => ({
  logger: { electron: { header: vi.fn(), info: vi.fn(), error: vi.fn() } },
}));
vi.mock("../../utils/paths.js", () => ({ getAppPath: () => "/app" }));
vi.mock("../../menu/menu.js", () => ({ setWindowMenu: vi.fn() }));
vi.mock("../../windows/index.js", () => ({
  createWindow: vi.fn(),
  createLogWindow: vi.fn(),
}));
vi.mock("../../windows/mainWindow.js", () => ({ loadView: vi.fn() }));

beforeEach(() => {
  vi.resetAllMocks();
  createWindow.mockReturnValue({
    maximize: vi.fn(),
    show: vi.fn(),
    focus: vi.fn(),
  });
  createLogWindow.mockReturnValue({ show: vi.fn() });
});

describe("mode service startup", () => {
  it.each(["testing", "competition"])(
    "waits for the backend before loading %s",
    async (mode) => {
      let ready;
      startBackend.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            ready = resolve;
          }),
      );
      const opening = openMode(1280, 800, mode);
      expect(startBackend).toHaveBeenCalledOnce();
      expect(loadView).not.toHaveBeenCalled();
      ready();
      await opening;
      expect(loadView).toHaveBeenCalledWith(`${mode}-view`, {});
      expect(startBlcuProgramming).not.toHaveBeenCalled();
    },
  );

  it("passes the selector's launch options to the backend", async () => {
    const options = { adjBranch: "main", disablePropagateFault: true };
    await openMode(1280, 800, "testing", options);
    expect(startBackend).toHaveBeenCalledWith(options);
  });

  it("lets the backend reuse its last options on a mode switch without them", async () => {
    await openMode(1280, 800, "competition");
    expect(startBackend).toHaveBeenCalledWith(undefined);
  });

  it("opens the window as it was when it is given its state", async () => {
    const window = {
      maximize: vi.fn(),
      setBounds: vi.fn(),
      setFullScreen: vi.fn(),
      show: vi.fn(),
      focus: vi.fn(),
    };
    createWindow.mockReturnValue(window);
    const bounds = { x: 10, y: 20, width: 900, height: 700 };
    const query = { workspace: "workspace-2" };

    await openMode(1280, 800, "testing", undefined, {
      bounds,
      isMaximized: false,
      isFullScreen: false,
      query,
    });

    expect(window.setBounds).toHaveBeenCalledWith(bounds);
    expect(window.maximize).not.toHaveBeenCalled();
    expect(loadView).toHaveBeenCalledWith("testing-view", { query });
  });

  it.each(["logging", "adj"])(
    "opens %s without starting services",
    async (mode) => {
      await openMode(1280, 800, mode);
      expect(loadView).toHaveBeenCalledWith(`${mode}-view`, {});
      expect(startBackend).not.toHaveBeenCalled();
      expect(startBlcuProgramming).not.toHaveBeenCalled();
      expect(createLogWindow).not.toHaveBeenCalled();
    },
  );

  it("starts the programming service before opening Flashing View", async () => {
    vi.useFakeTimers();
    try {
      const opening = openMode(1280, 800, "flashing");
      await vi.advanceTimersByTimeAsync(4999);
      expect(startBlcuProgramming).toHaveBeenCalledOnce();
      expect(loadView).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      await opening;
      expect(loadView).toHaveBeenCalledWith("flashing-view", {});
      expect(startBackend).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the selector's window", () => {
  const fit = (size, zoom = 1) => {
    screen.getDisplayMatching.mockReturnValue({
      workAreaSize: { width: 1366, height: 768 },
    });
    const window = {
      webContents: { getZoomFactor: () => zoom },
      getBounds: () => ({}),
      setContentSize: vi.fn(),
    };
    fitToContent(window, size);
    return window.setContentSize.mock.calls[0];
  };

  it("is as big as its content, without cutting a fraction of a pixel", () => {
    expect(fit({ width: 726, height: 552.64 })).toEqual([726, 553]);
  });

  it("follows the zoom, up to the size of the screen", () => {
    expect(fit({ width: 726, height: 552 }, 1.25)).toEqual([908, 690]);
    expect(fit({ width: 726, height: 552 }, 2)).toEqual([1366, 768]);
  });
});

describe("showing the selector", () => {
  /** Opens the selector; its page is loaded, or not, by `load`. */
  function open() {
    vi.spyOn(fs, "existsSync").mockReturnValue(true);
    screen.getDisplayMatching.mockReturnValue({
      workAreaSize: { width: 1366, height: 768 },
    });
    const window = new EventEmitter();
    let load;
    Object.assign(window, {
      webContents: { getZoomFactor: () => 1 },
      loadFile: () =>
        new Promise((resolve, reject) => (load = { resolve, reject })),
      isDestroyed: () => false,
      getBounds: () => ({}),
      setContentSize: vi.fn(),
      center: vi.fn(),
      show: vi.fn(),
      focus: vi.fn(),
      // As in Electron, it is not destroyed yet when this returns
      close: vi.fn(() => window.emit("close")),
    });
    BrowserWindow.mockImplementation(function () {
      return window;
    });
    const selected = showModeSelector(1366, 768);
    const send = (channel, ...args) =>
      ipcMain.emit(channel, { sender: window.webContents }, ...args);
    return { window, load, selected, send };
  }
  const size = { width: 726, height: 553 };
  const settle = () => new Promise((resolve) => setTimeout(resolve));

  beforeEach(() => ipcMain.removeAllListeners());

  it("centres it once it has the size of its card, and then shows it", async () => {
    const { window, load, send } = open();
    load.resolve();
    await settle();
    expect(window.show).not.toHaveBeenCalled();

    send("selector-size", size);
    await settle();
    expect(window.setContentSize).toHaveBeenCalledWith(726, 553);
    expect(window.center).toHaveBeenCalledOnce();
    expect(window.show).toHaveBeenCalledOnce();
  });

  it("doesn't show it over the view that its page picked at once", async () => {
    const { window, load, selected, send } = open();
    load.resolve();
    send("mode-selected", "logging");
    await selected;
    expect(window.close).toHaveBeenCalledOnce();

    send("selector-size", size);
    await settle();
    expect(window.show).not.toHaveBeenCalled();
  });

  it("opens no other view if it closes while it loads", async () => {
    const { load, selected, send } = open();
    send("mode-selected", "logging");
    await selected;
    load.reject(new Error("ERR_FAILED"));
    await settle();
    expect(createWindow).toHaveBeenCalledOnce();
    expect(startBackend).not.toHaveBeenCalled();
  });

  it("opens Testing View if its page can't be loaded", async () => {
    const { load, selected } = open();
    load.reject(new Error("ERR_FILE_NOT_FOUND"));
    await selected;
    expect(loadView).toHaveBeenCalledWith("testing-view", {});
  });
});
