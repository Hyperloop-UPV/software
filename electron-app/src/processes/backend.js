/**
 * @module processes
 * @description Runs the backend (the Rust `station` binary): starts it with
 * the user config and the options picked in the mode selector, shows its
 * output in the log window, and stops it so it can shut down in order.
 */

import AnsiToHtml from "ansi-to-html";
import { spawn } from "child_process";
import { dialog } from "electron";
import fs from "fs";
import { readConfig } from "../config/configInstance.js";
import { logger } from "../utils/logger.js";
import {
  getBackendWorkingDir,
  getBinaryPath,
  getUserConfigPath,
} from "../utils/paths.js";
import { appendBackendLog, clearLogWindow } from "../windows/logWindow.js";
import { formatBackendError, getHint, stripAnsi } from "./backendError.js";
import {
  DEFAULT_LAUNCH_OPTIONS,
  backendArgs,
  normalizeLaunchOptions,
} from "./backendOptions.js";

/** The line the backend traces once it accepts HTTP and WebSocket connections (`vehicle.rs`). */
const READY_LINE = "serving the ADJ catalogs and the WebSocket endpoint";

/**
 * How long to wait for {@link READY_LINE} before going on anyway. The ADJ
 * is downloaded before the backend listens, so this covers a slow clone.
 */
const STARTUP_TIMEOUT_MS = 30_000;

/** `shutdown_grace_ms` when the config cannot be read (the backend's default). */
const DEFAULT_SHUTDOWN_GRACE_MS = 5000;

/** Extra time, on top of the shutdown grace, before a stopping backend is killed. */
const STOP_MARGIN_MS = 2000;

const convert = new AnsiToHtml();

/** The running backend process, if any. */
let backendProcess = null;

/**
 * How long the running backend may take to stop. It is read when it starts:
 * by the time it stops, the config can have other settings than it has.
 * @type {Promise<number> | null}
 */
let backendStopTimeout = null;

/** The last error line the current run printed, for the crash dialog. */
let lastBackendError = null;

/** The options of the last start, reused by restarts and mode switches. */
let launchOptions = { ...DEFAULT_LAUNCH_OPTIONS };

/**
 * Remembers the last line of `text` that reports an error: a tracing line at
 * level ERROR, or anything on stderr (a panic, or output before tracing starts).
 * @param {string} text - Output with ANSI codes.
 * @param {boolean} fromStderr
 */
function rememberError(text, fromStderr) {
  const lines = stripAnsi(text)
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  const errors = fromStderr
    ? lines
    : lines.filter((line) => /^\S+\s+ERROR\s/.test(line));
  if (errors.length > 0) lastBackendError = errors[errors.length - 1];
}

/**
 * Starts the backend with the user config.
 * @param {{adjBranch?: string, disablePropagateFault?: boolean}} [options] -
 *   From the mode selector. Without them, the options of the last start.
 * @returns {Promise<import("child_process").ChildProcess>} Resolves once the
 *   backend is serving (or after {@link STARTUP_TIMEOUT_MS}); rejects if it
 *   cannot start or exits first.
 */
async function startBackend(options = launchOptions) {
  launchOptions = normalizeLaunchOptions(options);

  return new Promise((resolve, reject) => {
    let resolved = false;

    const backendBin = getBinaryPath("backend");
    const configPath = getUserConfigPath();

    if (!fs.existsSync(backendBin)) {
      logger.backend.error(`Backend binary not found: ${backendBin}`);
      dialog.showErrorBox(
        "Error",
        `Backend binary not found at: ${backendBin}`,
      );
      return reject(new Error(`Backend binary not found: ${backendBin}`));
    }

    const args = backendArgs(configPath, launchOptions);
    logger.backend.info(`Starting backend: ${backendBin} ${args.join(" ")}`);

    lastBackendError = null;
    const child = spawn(backendBin, args, { cwd: getBackendWorkingDir() });
    backendProcess = child;
    backendStopTimeout = stopTimeout();

    // Lines can be split across chunks: keep the unfinished one for the next.
    let pendingLine = "";

    child.stdout.on("data", (data) => {
      const text = data.toString();
      const trimmed = text.trim();
      if (trimmed) {
        logger.backend.info(trimmed);
        appendBackendLog(convert.toHtml(trimmed));
      }
      rememberError(text, false);

      const lines = (pendingLine + text).split("\n");
      pendingLine = lines.pop() ?? "";
      if (!resolved && lines.some((line) => line.includes(READY_LINE))) {
        logger.backend.info("Backend ready (serving HTTP and WebSocket)");
        clearTimeout(startupTimer);
        resolved = true;
        resolve(child);
      }
    });

    child.stderr.on("data", (data) => {
      const text = data.toString();
      logger.backend.error(text.trim());
      rememberError(text, true);
      appendBackendLog(convert.toHtml(text.trim()));
    });

    child.on("error", (error) => {
      logger.backend.error(`Failed to start backend: ${error.message}`);
      dialog.showErrorBox(
        "Backend Error",
        `Failed to start backend: ${error.message}`,
      );
      if (!resolved) {
        resolved = true;
        clearTimeout(startupTimer);
        return reject(new Error(`Failed to start backend: ${error.message}`));
      }
    });

    child.on("close", (code) => {
      logger.backend.info(`Backend process exited with code ${code}`);
      clearTimeout(startupTimer);
      if (backendProcess === child) backendProcess = null;

      if (resolved) return;
      resolved = true;

      const title =
        code !== 0 && code !== null
          ? "Backend Crashed"
          : "Backend Failed to Start";
      let errorMessage =
        code !== 0 && code !== null
          ? `Backend exited with code ${code}`
          : "Backend process closed before initialization completed";

      errorMessage += lastBackendError
        ? `\n\n${getHint(lastBackendError, formatBackendError(lastBackendError))}`
        : "\n\n(No error output captured)";
      lastBackendError = null;

      logger.backend.warning(errorMessage);
      dialog.showErrorBox(title, errorMessage);
      reject(new Error(errorMessage));
    });

    const startupTimer = setTimeout(() => {
      if (!resolved) {
        logger.backend.warning(
          "Backend ready signal not received - resolving after timeout",
        );
        resolved = true;
        resolve(child);
      }
    }, STARTUP_TIMEOUT_MS);
  });
}

/**
 * How long a stopping backend may take. It waits up to `shutdown_grace_ms`
 * for its event loop, then up to the same again for the other modules
 * (recordings included), so twice the grace, plus a margin.
 * @returns {Promise<number>}
 */
async function stopTimeout() {
  let grace = DEFAULT_SHUTDOWN_GRACE_MS;
  try {
    const configured = (await readConfig()).shutdown_grace_ms;
    if (Number.isInteger(configured) && configured >= 0) grace = configured;
  } catch {
    // Unreadable config: the backend's default.
  }
  return 2 * grace + STOP_MARGIN_MS;
}

/**
 * Stops the backend. On Linux and macOS it gets SIGINT, which it handles
 * like Ctrl+C: it stops the boards' connections and finishes the
 * recordings before exiting. If it is still running after
 * twice `shutdown_grace_ms` plus a margin, it is killed. On Windows a process
 * cannot be sent Ctrl+C, so it is terminated right away.
 * @returns {Promise<void>} Resolves once the process has exited.
 */
async function stopBackend() {
  const localBackendProcess = backendProcess;
  const running =
    localBackendProcess &&
    localBackendProcess.exitCode === null &&
    localBackendProcess.signalCode === null;

  if (!running) {
    logger.backend.warning("Backend process not found, skipping stop...");
    clearLogWindow();
    return;
  }

  const timeout = await backendStopTimeout;

  await new Promise((resolve) => {
    logger.backend.info("Stopping backend...");

    const fallbackTimer = setTimeout(() => {
      if (localBackendProcess.exitCode === null) {
        logger.backend.warning(
          "Backend did not exit gracefully, force killing...",
        );
        localBackendProcess.kill("SIGKILL");
      }
    }, timeout);
    fallbackTimer.unref();

    localBackendProcess.once("close", () => {
      clearTimeout(fallbackTimer);
      if (localBackendProcess === backendProcess) backendProcess = null;
      clearLogWindow();
      resolve();
    });

    localBackendProcess.kill(
      process.platform === "win32" ? undefined : "SIGINT",
    );
  });
}

/**
 * Restarts the backend with the options of the last start.
 * @returns {Promise<void>}
 */
async function restartBackend() {
  await stopBackend();
  // Brief pause so the OS fully releases ports before the new process binds them
  await new Promise((resolve) => setTimeout(resolve, 500));
  try {
    await startBackend();
    logger.electron.info("Backend restarted successfully");
  } catch (error) {
    logger.electron.error("Failed to restart backend:", error);
    throw error;
  }
}

export { READY_LINE, restartBackend, startBackend, stopBackend };
