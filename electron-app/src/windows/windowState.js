/**
 * @module windows
 * @description Reads what is needed to open a window again as it is now, and
 * applies it to the new one. On Wayland an app can neither read nor choose
 * the position of its windows, so there the system places them.
 */

/**
 * @typedef {Object} WindowState
 * @property {import("electron").Rectangle} bounds - Without maximizing.
 * @property {boolean} isMaximized
 * @property {boolean} isFullScreen
 * @property {Record<string, string>} query - The query of its URL, where
 *   Testing View keeps the active workspace of each window.
 */

/**
 * @param {import("electron").BrowserWindow} window
 * @returns {WindowState}
 */
export function getWindowState(window) {
  const { searchParams } = new URL(window.webContents.getURL());
  return {
    bounds: window.getNormalBounds(),
    isMaximized: window.isMaximized(),
    isFullScreen: window.isFullScreen(),
    query: Object.fromEntries(searchParams),
  };
}

/**
 * @param {import("electron").BrowserWindow} window
 * @param {WindowState} state - `query` is for whoever loads the page.
 */
export function restoreWindowState(window, state) {
  window.setBounds(state.bounds);
  if (state.isMaximized) window.maximize();
  if (state.isFullScreen) window.setFullScreen(true);
}
