/**
 * @module windows/settingsWindow
 * @description The settings in a window of their own, for the mode selector:
 * the form of Testing View's Settings, which its build also makes as a
 * separate page (`settings.html`). It has no menu of its own.
 */

import { BrowserWindow, dialog, screen } from "electron";
import fs from "fs";
import path from "path";
import { logger } from "../utils/logger.js";
import { getAppPath } from "../utils/paths.js";

let settingsWindow = null;

/**
 * Shows the settings window, or focuses it if it is already open.
 * @param {BrowserWindow | null} parentWindow - Window it opens over.
 * @param {string} [adjBranch] - The ADJ branch whose boards the form offers.
 * @returns {void}
 */
function showSettingsWindow(parentWindow, adjBranch) {
  if (settingsWindow && !settingsWindow.isDestroyed()) {
    settingsWindow.focus();
    return;
  }

  const appPath = getAppPath();
  const page = path.join(appPath, "renderer", "testing-view", "settings.html");
  if (!fs.existsSync(page)) {
    logger.electron.error(`Settings page not found: ${page}`);
    dialog.showErrorBox(
      "Settings not found",
      "The settings are part of Testing View. Build it again to use them here.",
    );
    return;
  }

  const { width, height } = screen.getPrimaryDisplay().workAreaSize;
  const window = new BrowserWindow({
    width: Math.min(860, width - 48),
    height: Math.min(820, height - 64),
    minWidth: Math.min(560, width - 48),
    minHeight: Math.min(420, height - 64),
    minimizable: false,
    modal: !!parentWindow,
    parent: parentWindow ?? undefined,
    title: "Settings",
    backgroundColor: "#181818",
    webPreferences: {
      preload: path.join(appPath, "preload.js"),
      contextIsolation: true,
      nodeIntegration: false,
    },
  });
  settingsWindow = window;

  // Nothing in the app menu applies to it. On macOS the menu bar belongs to
  // the application, not to a window, so it stays.
  window.removeMenu();

  window.on("closed", () => {
    if (settingsWindow === window) settingsWindow = null;
  });
  window
    .loadFile(page, adjBranch ? { query: { branch: adjBranch } } : {})
    .catch((error) => {
      logger.electron.error("Failed to load the settings window:", error);
    });
}

export { showSettingsWindow };
