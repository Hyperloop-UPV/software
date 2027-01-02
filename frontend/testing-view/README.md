# Testing View

The Testing View is the web interface used during vehicle testing sessions. It provides real-time telemetry charts and a filtering system for monitoring packet data from the pod.

It is built with **React**, **TypeScript**, and **Vite**, and runs embedded inside the Hyperloop Control Station Electron app.

---

## Features

### Workspaces

Workspaces are named tabs that each hold their own independent set of charts. You can create, rename, and delete workspaces, and switch between them at any time. Workspaces are saved as you change them and shared by every open Testing window; each window only keeps its own active workspace. They are still there after closing the app, or if it crashes.

### Charts

The charts panel displays live telemetry data as line charts within the active workspace. You can add, remove, and reorder charts via drag and drop. Each chart supports multiple data series and a configurable history limit that controls how many data points are kept in memory.

### Filtering

The filtering system lets you select which telemetry packets and commands are visible. Filters are organized in a tree matching the packet catalog structure, with search, select all, and clear all controls.

### Settings

A settings dialog edits the backend's `config.json` through Electron (`getConfig`/`saveConfig`): one accordion item per section, with a checkbox per TCP board, the TCP timings, logging (time unit, output path, flushing), the frontend heartbeat, UDP and SNTP, the pipeline, the event queues and the shutdown grace. Each number shows the backend's default as its placeholder, and an empty number is left out of the file so the backend uses that default. The ADJ branch and fault propagation are not in the file: they are picked in the Electron mode selector. Saving stops the backend, waits 5 seconds, and opens it and every window again, like a reboot: each window keeps its size and active workspace, and the backend its ADJ branch and fault propagation. The mode selector opens the same form in a window of its own (`settings.html`, a second page of this build), where saving only writes the file; that is why the form (`SettingsPanel`) must not use the store. The boards come from the backend or, when there is none, from Electron (`getAdjBoards`). The fields are in `src/constants/settingsSchema.ts`; a test checks their defaults against `backend/crates/station/config.json`.

### Key Bindings

The key bindings system lets you assign keyboard shortcuts to commands sent to the vehicle, as well as special built-in actions like starting, stopping, or toggling the logger.

---

## Scripts

| Script            | Description                                     |
| :---------------- | :---------------------------------------------- |
| `pnpm dev`        | Start the Vite dev server                       |
| `pnpm build`      | Type-check and build for production             |
| `pnpm build:e2e`  | Build in e2e mode (used by the `e2e` workspace) |
| `pnpm preview`    | Preview the production build                    |
| `pnpm lint`       | Run ESLint                                      |
| `pnpm test`       | Run unit tests once (Vitest)                    |
| `pnpm test:watch` | Run unit tests in watch mode                    |

---

## Tests

Unit tests are written with **Vitest**. The charts store, filtering store, and utility functions are covered.
