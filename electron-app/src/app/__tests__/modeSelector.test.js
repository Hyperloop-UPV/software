import { beforeEach, describe, expect, it, vi } from "vitest";
import { openMode } from "../modeSelector.js";
import { startBackend } from "../../processes/backend.js";
import { startBlcuProgramming } from "../../processes/blcuProgramming.js";
import { createLogWindow, createWindow } from "../../windows/index.js";
import { loadView } from "../../windows/mainWindow.js";

vi.mock("electron", () => ({
  app: {},
  BrowserWindow: vi.fn(),
  ipcMain: {},
  screen: {},
}));
vi.mock("../../processes/backend.js", () => ({
  startBackend: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../../processes/blcuProgramming.js", () => ({
  startBlcuProgramming: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("../../utils/logger.js", () => ({
  logger: { electron: { header: vi.fn(), error: vi.fn() } },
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
