# e2e

End-to-end tests for the whole app. Tests run against the real Electron application using **Playwright** with the `@playwright/test` electron driver.

---

## Overview

Tests are split into two Playwright projects:

| Project       | Directory            | Description                                                                                        |
| :------------ | :------------------- | :------------------------------------------------------------------------------------------------- |
| `ui`          | `tests/ui/`          | UI tests — launch the Electron app and interact with the UI                                        |
| `integration` | `tests/integration/` | Real renderer/main IPC, the backend's HTTP catalogs, WebSocket subscriptions and profile isolation |

Logging View also has a standalone browser suite in `tests/logging-view/`, using
`playwright.logging.config.ts`. Run `pnpm --dir e2e test:logging-view` from the
repository root. It starts Vite on port 9007 and verifies dashboard tabs, independent
signal/layout/time settings, keyboard navigation, and session resets without Electron
or a backend binary.
The suite also covers the tab settings popover, colors, drag and keyboard reordering,
and lock protection for tab metadata, plots, sidebar selection and time controls.
Compact controls in the tab bar and the expandable full controls are checked for
state preservation, lock protection and narrow layouts.

---

## UI Tests

These tests launch the full Electron app and cover startup, menus, additional Testing/Competition windows, About, charts and filters. Filter tests assert checkbox state after selecting/clearing, and exercise Escape and overlay clicks separately. Tests for the removed Backend menu controls have been retired; those controls are not restored by this suite.

---

## Fixtures

`fixtures/electron.ts` provides five custom Playwright fixtures:

| Fixture    | Description                                                                                      |
| :--------- | :----------------------------------------------------------------------------------------------- |
| `app`      | Launches Electron, selects Testing View, and waits for the Testing View and Backend Logs windows |
| `page`     | The main Testing window — waits for the real backend's `active` mode                             |
| `logPage`  | The Backend Logs window                                                                          |
| `selector` | The app left at its mode selector (`{ app, page }`), before any mode or backend starts           |
| `launch`   | Opens the app in Testing View; each call in a test reuses its profile, as when reopening the app |

The fixture clicks **Testing View** on the startup mode selector. Builds containing
only Testing View skip the selector automatically, which the fixture also supports.
Windows are located by their loaded URL, not their creation order. Electron is
closed even if startup or a test fails.

Each test gets a fresh temporary `userData` directory through the test-only
`fixtures/electron-main.cjs` bootstrap. It is removed after Electron closes,
including failures. Preferences and `localStorage` do not leak between cases or
into a developer's profile; persistence within one test remains testable.
The normal Electron entry point and the backend are unchanged. The selector is left
at its defaults: the backend downloads the `adjv3-software` ADJ branch (or uses the
ADJ it already has, offline) and propagates faults. Its configuration is also in the
temporary directory (`CONTROL_STATION_CONFIG`), created from
`backend/crates/station/config.json`: saving the settings in a test leaves
`electron-app/config.json` alone. Tests never send vehicle commands; the
WebSocket integration test only subscribes to connection state.

---

## Scripts

| Script                       | Description                                                           |
| :--------------------------- | :-------------------------------------------------------------------- |
| `pnpm build`                 | Build/copy Testing (e2e mode), Competition, Logging and ADJ renderers |
| `pnpm test`                  | Build those renderers then run UI and integration tests               |
| `pnpm test:ui`               | Build those renderers then run only `tests/ui`                        |
| `pnpm test:integration`      | Build those renderers then run the integration project                |
| `pnpm test:fast`             | Run all tests without rebuilding (assumes already built)              |
| `pnpm test:fast:ui`          | Run `tests/ui` without rebuilding                                     |
| `pnpm test:fast:integration` | Run integration tests without rebuilding                              |
| `pnpm test:logging-view`     | Run Logging View dashboard tests against a local Vite server          |
| `pnpm report`                | Open the last Playwright HTML report                                  |

The renderer build does not compile the backend or package Electron. It copies each
frontend once, preserving Testing's E2E build rather than rebuilding it in normal mode.
Use `:fast` variants when iterating against already-built renderers.

`pnpm build` also seeds the About credits. The About screen reads a snapshot of
contributor photographs and per-person commit counts that `generateCredits.js`
fetches from the GitHub API when the app is packaged; it is gitignored, so a
fresh clone — every CI run — has neither it nor the avatars beside it, and
`tests/ui/about.test.ts` would find an empty contributor list. The build writes
a fixed, offline fixture through `scripts/about-credits.mjs` when no usable
snapshot is on disk, and leaves a generated one untouched, so a developer's own
build stays what the About tests exercise locally. The suite never calls GitHub:
the About tests assert that the screen is entirely network-free.

---

## Requirements

- A platform-appropriate, prebuilt backend binary must exist in `electron-app/binaries/` (`node build.mjs --backend` in `electron-app/` builds the Rust station for this machine). CI builds it before running the suite.
- `testing-view` must be built in e2e mode (`build:e2e`), also handled automatically.
- About credits need no network or GitHub token: `pnpm build` seeds an offline fixture when nothing has generated the snapshot.
- Workers are set to `1` — Electron tests must run serially since only one app instance can run at a time.

CI builds all four tested views and runs both projects. `E2E_REQUIRED_VIEWS=testing,competition,logging,adj` makes missing CI build artifacts a failure instead of silently skipping cross-view tests. Fast local runs may still skip optional-view cases when testing a reduced build.

Renderers use the real backend, not mock mode. `NODE_ENV=test` only suppresses
automatic DevTools in Electron. Run the suite without another Control Station
backend using the same fixed ports.
