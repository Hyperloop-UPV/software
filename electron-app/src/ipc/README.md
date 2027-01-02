# IPC (`ipc/`)

Inter-Process Communication handlers for secure communication between the Electron main process and renderer (frontend) processes.

## Overview

Sets up IPC channels that allow the renderer process to safely use functions defined in main. All handlers use Electron's secure `ipcMain.handle()` API with context isolation enabled.

## Files

- `handlers.js` - IPC handler registration and implementation

## IPC Channels

### `get-current-view`

Returns the name of the currently active view (`"control-station"` or `"ethernet-view"`).

### `switch-view`

Switches the main window to a different view. Takes view name as parameter.

### `save-config`

Replaces the backend's `config.json` with the given object and restarts the current mode: every window is told (`restarting`), the backend stops, and after 5 seconds it starts with the new configuration and every window opens again, with its size and active workspace. In the mode selector nothing is running, so it only writes the file.

### `get-config`

Reads and returns the current application configuration object.

### `import-config`

Opens a file dialog to import a JSON configuration file (the current one is backed up first) and restarts the current mode, like `save-config`.

### `get-adj-branches`

Lists the ADJ repository's branches, sorted, for the mode selector. They come from the repository's git endpoint (`info/refs`, what `git ls-remote` reads), not from GitHub's REST API, whose anonymous limit a shared network uses up. Returns `{ branches, error }`: an empty list and the reason when they cannot be listed (offline, a 5 s timeout, GitHub refusing).

### `get-adj-boards`

Lists the boards of an ADJ branch, sorted, for the settings when there is no backend to ask. They are the keys of its `boards.json`, read from GitHub or, if that fails (offline, a 5 s timeout), from the ADJ already downloaded, which is what the backend would use. Without a branch it only reads the downloaded one: Testing View asks for that when the backend did not start. Returns an empty list when neither can be read.

### `open-settings`

Opens the settings in a window of their own, over the window that asked. Takes the ADJ branch whose boards they offer, and resolves once they are closed: the mode selector, whose Settings button uses it, disables itself until then, because on Linux a modal window does not block the one behind it.

### `open-about`

Opens the About window, the one Help > About opens, over the window that asked. The mode selector's About button uses it.

### `mode-selected` (sent, not invoked)

Sent by the mode selector with the mode and the backend's launch options, `{ adjBranch, disablePropagateFault }`. The backend is started with `--adj-branch <adjBranch>`, plus `--disable-propagate-fault` when it is true; an invalid branch falls back to `adjv3-software`.

### `flush-storage`

Writes the changes of the window's `localStorage` to disk. Chromium keeps them in memory for a while, so a crash would lose them. Testing View asks for it after saving its workspaces.

### `select-folder`

Opens a native folder selection dialog over the window that asked. Returns the selected folder path or `null` if cancelled.

## Functions

### `setupIpcHandlers()`

Registers all IPC handlers with the main process. Must be called before the app is ready.

## Dependencies

- `../config/configInstance.js` - Configuration read/write operations
- `../windows/mainWindow.js` - Window management and view switching
- `../processes/backend.js` - Backend process restart functionality
- `../utils/logger.js` - Error logging
- `electron` - IPC and dialog APIs

## Used By

- **`main.js`** - Sets up IPC handlers during application initialization

## Notes

- All handlers use try-catch blocks for error handling
- Errors are logged and re-thrown to the renderer
- Renderer accesses these via `window.electronAPI` exposed by `preload.js`
- Configuration changes restart the backend and open every window again, in the same mode

## See Also

- [`../../preload.js`](../../preload.js) - Preload script that exposes IPC to renderer
- [../config/README.md](../config/README.md) - Configuration management
- [../windows/README.md](../windows/README.md) - Window management
- [../processes/README.md](../processes/README.md) - Process management
