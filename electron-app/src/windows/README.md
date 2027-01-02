# Windows (`windows/`)

Window management module for the Electron application. Handles creation, configuration, and view switching for the main application window.

## Overview

Manages the primary and logs Electron `BrowserWindow` instances and provides functionality for switching between different application views (Competition View and Testing View).

## Files

- `logWindow.js` - Backend logs and messages
- `mainWindow.js` - Main window creation and management
- `additionalViewWindow.js` - Additional Testing and Competition windows sharing the existing backend
- `modalWindow.js` - Closes a modal window (About, Settings) before its parent: on X11 the app freezes otherwise
- `settingsWindow.js` - The settings in a window of their own, for the mode selector (`settings.html` of Testing View's build). The selector is disabled until it is closed
- `windowState.js` - Size, position and URL query of a window, to open it again as it was

In Testing and Competition modes, **Window > New Testing Window** opens an additional Testing renderer. Competition mode also offers **Window > New Competition Window** to open another Competition renderer. Both use the existing backend without replacing the main window or restarting services. Each entry is hidden if its renderer is not packaged. Secondary windows close independently; mode changes close them along with the other previous windows. Saving the settings closes them too, but opens them again as they were. On Wayland the system chooses their position, because an app cannot read or set it.

## Window Configuration

- **Default Size**: 1920x1080 pixels
- **Minimum Size**: 800x600 pixels
- **Title**: "Hyperloop Control Station"
- **Background Color**: `#1a1a1a` (dark theme)
- **Security**: Context isolation enabled, node integration disabled

## Available Views

- **Testing View** (default) - Testing interface, loads from `renderer/testing-view/index.html`
- **Competition View** - Competition interface, loads from `renderer/competition-view/index.html`

## Functions

### `createWindow()`

Creates and initializes the main application window. Loads default view, sets up menu, and opens DevTools in development mode.

### `reloadWindow()`

Reloads main window.

### `loadView(view)`

Switches the main window to display a different view. Updates window title and validates view file exists.

### `getCurrentView()`

Returns the name of the currently active view (`"control-station"` or `"ethernet-view"`).

### `getMainWindow()`

Returns the Electron `BrowserWindow` instance for the main window, or `null` if not created yet.

## Dependencies

- `../menu/menu.js` - For creating application menu
- `../utils/paths.js` - For resolving application paths
- `electron` - For BrowserWindow, app, and dialog APIs

## Used By

- **`main.js`** - Creates the window when the app is ready
- **`menu/menu.js`** - Uses view switching functionality
- **`ipc/handlers.js`** - Uses view switching and window access functions

## Notes

- Window automatically opens DevTools in development mode
- View file existence is validated before loading
- Error dialogs are shown if view files are missing
- Window reference is set to `null` when closed

## See Also

- [../menu/README.md](../menu/README.md) - Menu system that uses view switching
- [../ipc/README.md](../ipc/README.md) - IPC handlers that use window functions
- [../../main.js](../../main.js) - Application entry point that creates the window
