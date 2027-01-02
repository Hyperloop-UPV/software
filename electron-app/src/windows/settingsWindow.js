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
import { closeBeforeParent } from "./modalWindow.js";

let settingsWindow = null;

const untilClosed = (window) =>
  new Promise((resolve) => window.once("closed", () => resolve()));

/**
 * Shows the settings window, or focuses it if it is already open. On Linux a
 * modal window does not block its parent, so the parent's page has to disable
 * itself until this resolves; its menu shortcuts are ignored meanwhile.
 * @param {BrowserWindow | null} parentWindow - Window it opens over.
 * @param {string} [adjBranch] - The ADJ branch whose boards the form offers.
 * @returns {Promise<void>} Resolves once the window is closed.
 */
async function showSettingsWindow(parentWindow, adjBranch) {
  if (settingsWindow && !settingsWindow.isDestroyed()) {
    settingsWindow.focus();
    return untilClosed(settingsWindow);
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
    backgroundColor: "#11162d",
    webPreferences: {
      preload: path.join(appPath, "preload.js"),
      contextIsolation: true,
      nodeIntegration: false,
    },
  });
  settingsWindow = window;
  closeBeforeParent(window, parentWindow);

  // Nothing in the app menu applies to it. On macOS the menu bar belongs to
  // the application, not to a window, so it stays.
  window.removeMenu();

  parentWindow?.webContents.setIgnoreMenuShortcuts(true);
  window.on("closed", () => {
    if (settingsWindow === window) settingsWindow = null;
    if (parentWindow && !parentWindow.isDestroyed())
      parentWindow.webContents.setIgnoreMenuShortcuts(false);
  });
  window
    .loadFile(page, adjBranch ? { query: { branch: adjBranch } } : {})
    .catch((error) => {
      logger.electron.error("Failed to load the settings window:", error);
    });
  return untilClosed(window);
}

export { showSettingsWindow };
