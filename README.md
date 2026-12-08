# Hyperloop Control Station H11

![Testing View](https://raw.githubusercontent.com/Hyperloop-UPV/webpage/5c1c827d82d380689856ee61af43da30da22e0fc/src/assets/backgrounds/testing-view.png)

## Monorepo usage

This project implements `pnpm` workspaces and `turbo` pack to manage the development lifecycle across multiple languages and frameworks.

### Prerequisites

Before starting, ensure you have the following installed:

- **PNPM** (v10.26.0+)
- **Node.js** (v20+)
- **Rust** (for the backend; `rustup` installs the toolchain pinned in `backend/rust-toolchain.toml`)
- **Python** (v3.11+, for the BLCU programming service)

`pnpm install` automatically creates the Python virtual environment and installs dependencies for the BLCU programming service on Windows, macOS, and Linux.

---

### Workspaces Overview

Our `pnpm-workspace.yaml` defines the following workspaces:

| Workspace                      | Language | Description                                           |
| :----------------------------- | :------- | :---------------------------------------------------- |
| `testing-view`                 | TS/React | Web interface for telemetry testing                   |
| `competition-view`             | TS/React | UI for the competition                                |
| `flashing-view`                | TS/React | UI for flashing firmware to the BLCU board            |
| `backend`                      | Rust     | Data ingestion and pod communication server (`station`) |
| `blcu-programming`             | Python   | FastAPI service that flashes firmware to the BLCU board via TFTP |
| `hyperloop-control-station`    | JS       | The main Control Station electron desktop application |
| `e2e`                          | TS       | End-to-end tests for the whole app (Playwright)       |
| `@hyperloopupv/frontend-kit`  | TS/React | Shared UI components, hooks, icons and the WebSocket layer (its `./core` subpath) |
| `@hyperloopupv/eslint-config`     | ESLint   | Common ESLint configuration (frontend-kit)            |
| `@hyperloopupv/typescript-config` | TS       | Common TypeScript configuration (frontend-kit)        |

---

### Terminal Commands

These commands should be executed from the root directory (`/software`).

> **Note:** If you prefer to run scripts from a specific `package.json`, you can `cd` into the folder and execute them with `pnpm` without filtering.

#### Global Development Scripts

- `pnpm dev` – Runs the frontends and the backend (with `backend/crates/station/config-dev.json`) in a single terminal window.
- `pnpm dev:main` – Runs the frontends and the backend (release build) with the standard `backend/crates/station/config.json`.

#### Turbo Filtering

All Turbo scripts support filtering to target specific workspaces:

- `pnpm dev --filter testing-view` – Runs the `dev` script specifically for the Testing View.

> **! Important:** You must refer to a workspace by the `name` field defined in its local `package.json`.

#### Lifecycle Scripts

- `pnpm build` – Compiles every package in the monorepo (the Rust backend, the BLCU service, and Vite apps).
- `pnpm test` – Runs the Vitest suites (electron-app, testing-view) and the Playwright e2e tests. Cargo tests run from `backend/` with `cargo test --workspace`.
- `pnpm lint` – Runs ESLint across all TypeScript packages.
- `pnpm preview` – Previews the production Vite builds for the frontend applications.

#### Electron App Scripts

- `pnpm start` – Launches the Electron app directly (requires a prior build).
- `pnpm build:win` – Packages the Electron app for Windows.
- `pnpm build:linux` – Packages the Electron app for Linux.
- `pnpm build:mac` – Packages the Electron app for macOS.

#### Frontend View Scripts

- `pnpm build:testing-view` – Builds only the Testing View frontend.
- `pnpm build:competition-view` – Builds only the Competition View frontend.
- `pnpm build:flashing-view` – Builds only the Flashing View frontend.

#### Utility Scripts

- `pnpm ui:add <component-name>` - To add shadcn/ui components

  > Note: don't forget to also include it in frontend-kit/kit/src/components/shadcn/index.ts to be able to access it from @hyperloopupv/frontend-kit
---

### Releases

Two independent releases, from two workflows that do not touch each other.

| What | Workflow | Produces |
| :--- | :--- | :--- |
| The desktop app | **Release Electron App** | Tag `v<version>` and a GitHub release with the installers |
| The shared frontend package | **Publish Frontend Kit** | `@hyperloopupv/frontend-kit` on npmjs.com, plus tag `frontend-kit-v<version>` |

Both are manual, from the Actions tab. The kit versions on its own semver
rather than the Control Station's, so a frontend in another repository can read
its number and judge an upgrade.

Publishing the kit **defaults to a dry run**: it builds, packs, prints the
tarball and attaches it, without publishing. Run it that way first. A published
npm version can never be reused.

The full procedure, what each step of the run does, and the traps worth knowing
before you touch it, are in
[`frontend/frontend-kit/kit/README.md`](frontend/frontend-kit/kit/README.md#releasing).
