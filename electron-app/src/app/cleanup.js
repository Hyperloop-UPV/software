/**
 * @module app/cleanup
 * @description Cleanup utilities for terminating leftover processes from previous sessions.
 */

import { execFileSync } from "child_process";
import path from "path";
import { logger } from "../utils/logger.js";
import { getBinaryPath } from "../utils/paths.js";

/**
 * Terminates any leftover backend processes from previous sessions.
 * Prevents backend/log windows from appearing before user selects a mode.
 * @returns {Promise<void>}
 */
async function cleanupLeftoverBackendProcesses() {
  // pgrep only exists on Linux and macOS.
  if (process.platform === "win32") return;
  try {
    const binary = path.basename(getBinaryPath("backend"));
    let out = "";
    try {
      out = execFileSync("pgrep", ["-f", binary]).toString().trim();
    } catch {
      // pgrep exits with 1 when nothing matches.
    }
    if (out) {
      const pids = out.split(/\s+/).filter(Boolean);
      for (const pid of pids) {
        try {
          process.kill(Number(pid), "SIGTERM");
          logger.electron.info(`Terminated leftover backend pid=${pid}`);
        } catch (e) {
          logger.electron.debug(`Failed to terminate pid ${pid}:`, e);
        }
      }
    }
  } catch (e) {
    logger.electron.debug("Error checking/killing leftover backends:", e);
  }
}

export { cleanupLeftoverBackendProcesses };
