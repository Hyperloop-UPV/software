/**
 * @module app/adjBoards
 * @description The boards the ADJ declares, for the settings form when no
 * backend is running to ask (the mode selector, or a backend that could not
 * start).
 */

import { readFile } from "node:fs/promises";
import path from "node:path";
import { normalizeLaunchOptions } from "../processes/backendOptions.js";
import { logger } from "../utils/logger.js";
import { getBackendCachePath } from "../utils/paths.js";

/** The ADJ file whose keys are the names of the boards. */
const BOARDS_FILE = "boards.json";

/** How long GitHub may take before the downloaded ADJ is used instead. */
const TIMEOUT_MS = 5000;

/** Where GitHub serves the board list of an ADJ branch. */
const boardsUrl = (branch) =>
  `https://raw.githubusercontent.com/Hyperloop-UPV/adj/refs/heads/${branch}/${BOARDS_FILE}`;

/**
 * The board names in the text of a `boards.json`.
 * @param {string} text
 * @returns {string[]} Sorted.
 * @throws {Error} If it is not a JSON object.
 */
function parseBoards(text) {
  const boards = JSON.parse(text);
  if (typeof boards !== "object" || boards === null || Array.isArray(boards)) {
    throw new Error(`${BOARDS_FILE} is not a list of boards`);
  }
  return Object.keys(boards).sort((a, b) => a.localeCompare(b));
}

async function fetchBoards(branch, fetchImpl, timeoutMs) {
  const response = await fetchImpl(boardsUrl(branch), {
    signal: AbortSignal.timeout(timeoutMs),
  });
  if (!response.ok) throw new Error(`GitHub answered ${response.status}`);
  return parseBoards(await response.text());
}

/** The boards of the ADJ the backend downloaded last. */
const readDownloadedBoards = async () =>
  parseBoards(
    await readFile(
      path.join(getBackendCachePath(), "adj", BOARDS_FILE),
      "utf8",
    ),
  );

/**
 * Lists the boards of an ADJ branch the way the backend will find them: from
 * GitHub or, if that fails (no internet), from the ADJ already downloaded.
 * @param {string} [branch] - Without it, those of the downloaded ADJ.
 * @param {{fetchImpl?: typeof fetch, timeoutMs?: number}} [options]
 * @returns {Promise<string[]>} Sorted; empty if neither can be read.
 */
async function getAdjBoards(
  branch,
  { fetchImpl = fetch, timeoutMs = TIMEOUT_MS } = {},
) {
  if (branch) {
    const { adjBranch } = normalizeLaunchOptions({ adjBranch: branch });
    try {
      return await fetchBoards(adjBranch, fetchImpl, timeoutMs);
    } catch (error) {
      logger.electron.warning(
        `Could not list the boards of the ADJ branch ${adjBranch} (${error.message}). Using the downloaded ADJ.`,
      );
    }
  }
  try {
    return await readDownloadedBoards();
  } catch (error) {
    logger.electron.warning(
      `Could not list the boards of the downloaded ADJ: ${error.message}`,
    );
    return [];
  }
}

export { boardsUrl, getAdjBoards };
