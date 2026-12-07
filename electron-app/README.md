# Hyperloop Control Station - Electron App

The main Electron application that provides the control interface for the Hyperloop pod.

## Overview

Desktop application built with Electron that manages the Hyperloop pod control system. Handles backend process management, BLCU programming API process management, configuration, and provides multiple frontend views for competition and testing.

## Project Structure

- `src/` - Source code for Electron main process
- `main.js` - Electron main process entry point
- `preload.js` - Preload script for secure IPC
- `build.mjs` - Script used for building other projects (base for package.json scripts)

## Development Mode - Temporary Files

When running in development mode (unpackaged), the application creates temporary files and directories in the project root:

- `config.json` - The backend's configuration, created on first run from the template at `backend/crates/station/config.json` (the same file is bundled as the template of the packaged app). It is what the Settings menu of the Testing View edits. See `backend/crates/station/src/config/README.md` for every field.

- `version.json` - The app version `config.json` came from. When the app version changes, `config.json` is replaced by the new release's template (after a backup), so a new release always starts from the configuration it ships with.

- `config.json.backup-{timestamp}` - Automatic backups, made when importing a configuration and before a new release replaces `config.json`.

- `logger/` - Recordings of the backend, with the default `logging.logging_path` (`.`): the backend runs in the folder of `config.json`.

- `binaries/` - Directory containing compiled backend and BLCU programming executables for your platform. These are generated during the build process, when running `pnpm run build`.

- `renderer/` - Directory containing built frontend views (testing-view, competition-view, flashing-view). These are generated during the build process, when running `pnpm run build`. All its content is ignored, except `mode-selector`

- `dist/` - Build output directory containing compiled and packaged application files. Generated during build and distribution processes, when running `pnpm run dist`.

**Note**: These files and directories are created in the `electron-app/` directory root during development. In production (packaged) mode:

- **Configuration and recordings**: Stored in Electron's `userData`, `{UserConfigDir}/hyperloop-control-station/`
  - `version.json`
  - Config file and backups: `{UserConfigDir}/hyperloop-control-station/configs/`
  - Recordings: `{UserConfigDir}/hyperloop-control-station/configs/logger/` (with the default `logging.logging_path`)

- **ADJ**: Downloaded by the backend to `{UserCacheDir}/hyperloop-control-station/adj/` (Rust's `dirs::cache_dir()`), from the branch picked in the mode selector

- Binaries and resources are bundled within the application package.

Typical locations:

- **Windows**:
  - UserConfigDir: `%APPDATA%\`
  - UserCacheDir: `%LOCALAPPDATA%\`
- **macOS**:
  - UserConfigDir: `~/Library/Application Support/`
  - UserCacheDir: `~/Library/Caches/`
- **Linux**:
  - UserConfigDir: `~/.config/`
  - UserCacheDir: `~/.cache/`

## Quick Start

```
# Install dependencies
pnpm install

# Build backend, BLCU programming API, and frontends
pnpm run build

# Run in development mode (you MUST run `pnpm run build` BEFORE!)
pnpm start
```

## Build for production

This script creates distributables and executables.  
**Note**: You must run `pnpm run build` for this script to work correctly.

```
pnpm run dist:win    # Windows
pnpm run dist:mac    # macOS
pnpm run dist:linux  # Linux
```

### macOS Requirements

On macOS, the backend requires the loopback address `127.0.0.9` to be configured. If you encounter a "can't assign requested address" error when starting the backend, run:

```
sudo ifconfig lo0 alias 127.0.0.9 up
```

## Available Scripts

```
- `pnpm run build` - Build all frontend views and the backend (for this machine)
- `pnpm run build:testing` - Build only the Testing View (and copy to renderer/)
- `pnpm run build:competition` - Build only the Competition View (and copy to renderer/)
- `pnpm run build:flashing` - Build only the Flashing View (and copy to renderer/)
- `pnpm start` - Run application in development mode
- `pnpm run dist` - Build production executable
- `pnpm test` - Run tests
- `pnpm build-icons` - build icon from the icon.png file in the `/electron-app` folder
...and many custom variations (see package.json)

# Only works and makes sense after running `pnpm run dist`
- `pnpm run asar:{platform}` - Shows .asar application package content for [win, linux, mac] platforms
```

## Architecture

- **Backend Process**: the Rust backend (`station`, built from `backend/`), started with `--config <config.json> --adj-branch <branch> [--disable-propagate-fault]`
- **BLCU Programming Process**: Packaged FastAPI/TFTP API for firmware transfers
- **Configuration**: the backend's `config.json`, read and written as JSON
- **Views**: Multiple frontend interfaces (Competition, Testing & Flashing)

- **Mode Selector**: html5 file to chose the mode of the app (testing, competition, flashing...). Placed at `renderer/mode-selector`. Under the mode buttons, one row holds how the backend starts and **Set up kernel**:
  - **ADJ branch**: the branch the backend downloads, from the list of the ADJ repository's branches on GitHub. The list is read from the repository's git endpoint, like `git ls-remote` (GitHub's REST API allows 60 anonymous requests an hour per public IP, which a shared network uses up). It is a combobox: clicking it lists every branch, typing filters them, and a branch that is not listed (offline, or just created) can be typed in; one the ADJ does not list is flagged. Its list is drawn in the page, because a `<select>` or `<datalist>` opens an OS popup, which never shows in the selector's frameless, transparent window on Linux. The last one picked is remembered; the first time, `adjv3-software`. Offline, the list cannot be fetched and the backend uses the ADJ it already has.
  - **Disable propagate fault**: when checked, a board's fault is shown but not sent to the other boards (`--disable-propagate-fault`). It always starts unchecked, and turns amber when checked.
  - The footer holds the app version with an **About** button (it opens the About window, like Help > About), the team's signature and the copyright, on one line.

## Dependencies

- `electron` - Desktop application framework
- `electron-store` - Persistent storage
- `asar` - Library for working with .ASAR files

## See Also

- [src/README.md](./src/README.md) - Main process source code
- [src/config/README.md](./src/config/README.md) - Configuration management
- [src/ipc/README.md](./src/ipc/README.md) - IPC handlers
- [src/processes/README.md](./src/processes/README.md) - Process management
- [package.json](./package.json) - Package.json with available scripts
