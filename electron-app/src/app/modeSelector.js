/**
 * @module app/modeSelector
 * @description Mode selector window and logic for initial app mode selection.
 */

import { app, BrowserWindow, ipcMain, screen } from "electron";
import fs from "fs";
import path from "path";
import { startBackend } from "../processes/backend.js";
import { startBlcuProgramming } from "../processes/blcuProgramming.js";
import { logger } from "../utils/logger.js";
import { getAppPath } from "../utils/paths.js";
import { createLogWindow, createWindow } from "../windows/index.js";
import { loadView } from "../windows/mainWindow.js";
import { restoreWindowState } from "../windows/windowState.js";
import { setWindowMenu } from "../menu/menu.js";

/** How long the selector's page may take to say its size before it is shown anyway. */
const SIZE_TIMEOUT_MS = 1000;

const VALID_MODES = {
  testing: "testing-view",
  flashing: "flashing-view",
  competition: "competition-view",
  logging: "logging-view",
  adj: "adj-view",
  default: "testing-view",
};

/**
 * Gives a window the size of its content, or the screen's if it is bigger.
 * @param {BrowserWindow} window
 * @param {{width: number, height: number}} size - In CSS pixels.
 */
function fitToContent(window, { width, height }) {
  const zoom = window.webContents.getZoomFactor();
  const { workAreaSize } = screen.getDisplayMatching(window.getBounds());
  window.setContentSize(
    Math.min(Math.ceil(width * zoom), workAreaSize.width),
    Math.min(Math.ceil(height * zoom), workAreaSize.height),
  );
}

/**
 * Creates and displays the mode selector window.
 * Returns a Promise that resolves when user selects a mode.
 * @param {number} screenWidth
 * @param {number} screenHeight
 * @returns {Promise<{mode: string, view: string, mainWindow: BrowserWindow}>}
 */
async function showModeSelector(screenWidth, screenHeight) {
  return new Promise(async (resolve, reject) => {
    let modeSelected = false;
    let isClosing = false;
    let onSized;
    const sized = new Promise((resolve) => (onSized = resolve));
    const selectorWindow = new BrowserWindow({
      // The size of the card, for when the page does not say it. Transparent
      // for its round corners.
      width: 726,
      height: 560,
      useContentSize: true,
      frame: false,
      transparent: true,
      backgroundColor: "#00000000",
      fullscreen: false,
      fullscreenable: false,
      maximizable: false,
      resizable: false,
      hasShadow: false,
      show: false,
      webPreferences: {
        preload: path.join(getAppPath(), "preload.js"),
        contextIsolation: true,
        nodeIntegration: false,
      },
      title: "Hyperloop UPV Control Station",
    });

    setWindowMenu(selectorWindow, { isSelector: true });

    // isDestroyed() stays false until it has closed
    selectorWindow.on("close", () => (isClosing = true));
    selectorWindow.on("closed", () => {
      ipcMain.removeListener("mode-selected", onModeSelected);
      ipcMain.removeListener("selector-size", onSize);
      // Closing the selector cancels startup, including return-to-selector flows
      // where the previous application's windows are still hidden.
      if (!modeSelected) app.quit();
    });

    const selectorPath = path.join(
      getAppPath(),
      "renderer",
      "mode-selector",
      "index.html",
    );

    if (!fs.existsSync(selectorPath)) {
      logger.electron.warning(
        "Mode selector UI not found, using default testing-view",
      );
      modeSelected = true;
      resolve(handleSelectorFallback(screenWidth, screenHeight));
      selectorWindow.close();
      return;
    }

    logger.electron.info(`Mode selector found: ${selectorPath}`);

    ipcMain.on("mode-selected", onModeSelected);
    ipcMain.on("selector-size", onSize);

    try {
      await selectorWindow.loadFile(selectorPath);
      // On Wayland the system centres it as it appears, so it must have its
      // size by then
      await Promise.race([
        sized,
        new Promise((resolve) => setTimeout(resolve, SIZE_TIMEOUT_MS)),
      ]);
      // With a single view, the page picks it at once and this is over
      if (!isClosing && !selectorWindow.isDestroyed()) {
        selectorWindow.center();
        selectorWindow.show();
        selectorWindow.focus();
      }
    } catch (err) {
      // Closing it while it loads also fails the load, but nothing is missing
      if (isClosing || selectorWindow.isDestroyed()) return;
      logger.electron.error("Failed to load selector UI:", err);
      modeSelected = true;
      resolve(handleSelectorFallback(screenWidth, screenHeight));
      selectorWindow.close();
      return;
    }

    function onSize(event, size) {
      if (event.sender !== selectorWindow.webContents) return;
      fitToContent(selectorWindow, size);
      onSized();
    }

    // Listen for mode selection from renderer. `options` are the backend's
    // launch options (ADJ branch, fault propagation); startBackend checks them.
    async function onModeSelected(event, mode, options) {
      if (event.sender !== selectorWindow.webContents || modeSelected) return;
      modeSelected = true;
      ipcMain.removeListener("mode-selected", onModeSelected);
      try {
        resolve(await openMode(screenWidth, screenHeight, mode, options));
      } catch (error) {
        logger.electron.error("Error handling mode selection:", error);
        reject(error);
      } finally {
        try {
          selectorWindow.close();
        } catch (e) {}
      }
    }
  });
}

/**
 * Open a mode using the same service startup sequence as the selector.
 * @param {number} screenWidth
 * @param {number} screenHeight
 * @param {string} mode
 * @param {{adjBranch?: string, disablePropagateFault?: boolean}} [options] -
 *   The backend's launch options from the selector. Without them (a mode
 *   switch from the menu), the backend reuses those of its last start.
 * @param {import("../windows/windowState.js").WindowState} [windowState] -
 *   How to open the window. Without it, maximized.
 */
async function openMode(screenWidth, screenHeight, mode, options, windowState) {
  const view = VALID_MODES[mode] || VALID_MODES.default;
  const mainWindow = createWindow(screenWidth, screenHeight, null);
  if (windowState) restoreWindowState(mainWindow, windowState);
  else mainWindow.maximize();
  logger.electron.header("Main application window created");

  await startServices(screenWidth, screenHeight, view, options);
  loadView(view, windowState ? { query: windowState.query } : {});
  mainWindow.show();
  mainWindow.focus();

  return { mode, view, mainWindow };
}

/**
 * Starts services based on the selected view.
 * - testing-view: Backend only
 * - flashing-view: BLCU Programming only
 * @param {number} screenWidth
 * @param {number} screenHeight
 * @param {string} view - The selected view mode
 * @param {{adjBranch?: string, disablePropagateFault?: boolean}} [options] - The backend's launch options
 * @returns {Promise<void>}
 */
async function startServices(screenWidth, screenHeight, view, options) {
  // Start backend for testing and competition views
  if (view === "testing-view" || view === "competition-view") {
    const logWindow = createLogWindow(screenWidth, screenHeight);
    logWindow.show(); // Show the log window

    try {
      await startBackend(options);
      logger.electron.header("Backend process spawned");
    } catch (err) {
      logger.electron.error("Failed to start backend:", err);
      if (logWindow && !logWindow.isDestroyed()) {
        logWindow.close();
      }
    }
  }

  // Start BLCU Programming only for flashing view
  if (view === "flashing-view") {
    try {
      await startBlcuProgramming();
      logger.electron.header("BLCU programming process spawned");
      // Wait 5 seconds to ensure that BLCU programming (backend of frontend) is fully initialized
      await new Promise((resolve) => setTimeout(resolve, 5000));
    } catch (err) {
      logger.electron.error("Failed to start BLCU programming:", err);
    }
  }
}

/**
 * Handles fallback when selector is not available or fails.
 * @param {number} screenWidth
 * @param {number} screenHeight
 * @returns {Promise<{mode: string, view: string, mainWindow: BrowserWindow}>}
 */
async function handleSelectorFallback(screenWidth, screenHeight) {
  return openMode(screenWidth, screenHeight, "default");
}

export { fitToContent, handleSelectorFallback, openMode, showModeSelector };
