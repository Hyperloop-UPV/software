/**
 * @module windows/modalWindow
 * @description What the modal windows (About, Settings) have in common.
 */

import { app } from "electron";

/**
 * Closes a modal window before its parent, or before the app quits. On X11,
 * the whole app freezes if a window goes while a modal one is over it.
 * @param {BrowserWindow} window
 * @param {BrowserWindow | null} [parentWindow]
 * @returns {void}
 */
function closeBeforeParent(window, parentWindow) {
  if (!parentWindow) return;
  const close = () => {
    if (!window.isDestroyed()) window.destroy();
  };
  parentWindow.on("close", close);
  // Quitting ends in app.exit(), which sends no "close"
  app.on("before-quit", close);
  window.once("closed", () => {
    app.removeListener("before-quit", close);
    if (!parentWindow.isDestroyed())
      parentWindow.removeListener("close", close);
  });
}

export { closeBeforeParent };
