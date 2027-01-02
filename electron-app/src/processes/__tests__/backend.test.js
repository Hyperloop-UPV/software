import { EventEmitter } from "node:events";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { spawn } from "child_process";
import { readConfig } from "../../config/configInstance.js";
import { READY_LINE, startBackend, stopBackend } from "../backend.js";

vi.mock("electron", () => ({ dialog: { showErrorBox: vi.fn() } }));
vi.mock("child_process", () => ({ spawn: vi.fn() }));
vi.mock("fs", () => ({ default: { existsSync: () => true } }));
vi.mock("../../config/configInstance.js", () => ({ readConfig: vi.fn() }));
vi.mock("../../utils/logger.js", () => ({
  logger: { backend: { info: vi.fn(), warning: vi.fn(), error: vi.fn() } },
}));
vi.mock("../../utils/paths.js", () => ({
  getBackendWorkingDir: () => "/app",
  getBinaryPath: () => "/app/backend",
  getUserConfigPath: () => "/app/config.json",
}));
vi.mock("../../windows/logWindow.js", () => ({
  appendBackendLog: vi.fn(),
  clearLogWindow: vi.fn(),
}));

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

it("lets the backend finish with the shutdown grace it was started with", async () => {
  const child = new EventEmitter();
  child.stdout = new EventEmitter();
  child.stderr = new EventEmitter();
  child.exitCode = null;
  child.signalCode = null;
  child.kill = vi.fn();
  spawn.mockReturnValue(child);

  readConfig.mockResolvedValue({ shutdown_grace_ms: 5000 });
  const starting = startBackend();
  child.stdout.emit("data", `${READY_LINE}\n`);
  await starting;

  // The settings are saved before the backend stops
  readConfig.mockResolvedValue({ shutdown_grace_ms: 0 });
  const stopping = stopBackend();
  await vi.advanceTimersByTimeAsync(11_999);
  expect(child.kill).not.toHaveBeenCalledWith("SIGKILL");
  await vi.advanceTimersByTimeAsync(1);
  expect(child.kill).toHaveBeenCalledWith("SIGKILL");

  child.emit("close", null);
  await stopping;
});
