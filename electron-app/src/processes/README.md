# Processes (`processes/`)

Process management module for spawning and controlling external processes (backend and BLCU programming service).

## Overview

Manages the lifecycle of external binary processes spawned by the Electron application. Handles process spawning, output logging, error handling, and graceful shutdown.

## Files

- `backend.js` - Backend process management
- `backendOptions.js` - The backend's flags from the mode selector's options
- `backendError.js` - Crash-dialog text for the backend's errors
- `blcuProgramming.js` - BLCU programming (Python/FastAPI) process management

---

## Backend Process (`backend.js`)

Manages the Rust backend (`station`, built from `backend/`) that handles data ingestion and pod communication.

### Functions

- `startBackend(options)` - Spawns the backend binary, buffering its output for the log window so it can be closed and reopened without restarting the process. `options` are `{ adjBranch, disablePropagateFault }` from the mode selector; without them, the options of the last start are used
- `stopBackend()` - Stops the backend so it can shut down in order (see below)
- `restartBackend()` - Stops and restarts the backend process with the same options

### Behavior

- Validates the binary exists before starting
- Runs the backend in the folder of `config.json`, so a relative `logging.logging_path` is resolved there
- Arguments: `--config <config.json> --adj-branch <branch>`, plus `--disable-propagate-fault` when it is checked in the selector. A branch that is not a valid branch name, or starts with `-`, falls back to `adjv3-software`
- Ready when the backend traces `serving the ADJ catalogs and the WebSocket endpoint`, or after 30 s (the ADJ is downloaded first)
- Streams the output to the log window via IPC. The backend traces to stdout: the last `ERROR` line (or anything on stderr) is shown, with advice for known errors, if it exits before it is ready
- Stopping: on Linux and macOS it gets SIGINT, which the backend handles like Ctrl+C (it stops the boards' connections and finishes the recordings). It is killed if it is still running after twice the `shutdown_grace_ms` it was started with (the backend waits that long for its event loop, then again for the other modules) plus 2 s. On Windows a process cannot be sent Ctrl+C, so it is terminated right away

---

## BLCU Programming Process (`blcuProgramming.js`)

Manages the PyInstaller-compiled BLCU programming binary that serves the FastAPI HTTP server for the Flashing View.

### Functions

- `startBlcuProgramming()` - Spawns the BLCU binary and resolves when the process is running
- `stopBlcuProgramming()` - Stops the BLCU process gracefully

### Behavior

- Resolves the platform-specific binary name from `electron-app/binaries/`
- Sets `BLCU_API_HOST` and `BLCU_API_PORT` environment variables (defaults: `127.0.0.1:8069`)
- Logs process stdout/stderr via `logger.process()`
- Exits the Electron app if the binary cannot be found

---

## Dependencies

- `../utils/paths.js` - Binary path resolution
- `../utils/logger.js` - Process output logging
- `child_process` - Process spawning
- `electron` - Dialog and app APIs

## Used By

- **`app/modeSelector.js`** - Starts the appropriate process for the selected mode (backend for testing/competition, BLCU for flashing)
- **`main.js`** - Stops all processes on app quit

## See Also

- [../ipc/README.md](../ipc/README.md) - IPC handlers
- [../utils/README.md](../utils/README.md) - Utility functions (paths, logger)
- [../windows/README.md](../windows/README.md) - Window management
