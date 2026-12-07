# Hyperloop Control Station Build System

The project uses a unified, modular build script (`electron-app/build.mjs`) to handle building the backend (Rust, the `station` package of `backend/`), the BLCU programming API (Python/PyInstaller), and frontends (React/Vite) for the Electron application.

## Prerequisites

- **Node.js** & **pnpm**
- **Rust** (`rustup`; the toolchain is pinned in `backend/rust-toolchain.toml`)
- **Python 3** (for building the BLCU programming API executable)

## Basic Usage

Run the build script from the `electron-app` directory (or via npm scripts).

```sh
# Build EVERYTHING (Backend, BLCU API, Frontends)
pnpm build

# OR
node build.mjs
```

## Configuration

The build configuration is defined in `electron-app/build.mjs` within the `CONFIG` object.

## Build Specific Components

You can build individual components by passing their flag.

```sh
# Build only the Backend
node build.mjs --backend

# Build only the BLCU programming API executable
node build.mjs --blcu-programming

# Build only the Testing View
node build.mjs --testing-view

# Build only the Competition View
node build.mjs --competition-view

# Build only the Flashing View
node build.mjs --flashing-view
```

## Platform Targeting

By default, the backend is built for this machine only, with `cargo build -p station --release`, and copied to `binaries/backend-<os>-<arch>[.exe]`. A platform flag builds it for that platform instead, with `cargo build --target <triple>`; that needs the target's toolchain (`rustup target add <triple>`) and its linker, so releases build each platform on its own runner.

```sh
# Build the backend for Windows (x86_64-pc-windows-msvc)
node build.mjs --backend --win

# Build BLCU API for the current Windows host
node build.mjs --blcu-programming --win

# Build everything for Linux
node build.mjs --linux
```

The BLCU programming API is packaged with PyInstaller and cannot be cross-compiled. Build it on the same OS as the Electron release target.

## Advanced: Overwriting Commands

The build script allows you to override configuration properties on the fly. This is useful for CI pipelines where you might want to use different build commands or flags.

**Syntax**: `--[target].[property]="value"`

### Examples

```sh
# Change the output directory
node build.mjs --backend --backend.output="./dist/bin"

# Pass arguments to the underlying tools (cargo build ... -v)
node build.mjs --backend -- -v
```
