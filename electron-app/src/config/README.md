# Config (`config/`)

The backend's configuration file, `config.json`, as the Electron app keeps
it: created from the template shipped with the app, replaced by a new
release's template, and read and written as JSON for the Settings menu of
the Testing View. Which fields it holds is documented with the backend, in
[`backend/crates/station/src/config/README.md`](../../../backend/crates/station/src/config/README.md).
The backend refuses unknown fields, so the file is always written as a whole.

## Files

- `configManager.js` - `ConfigManager`: template copy, version check, read, write, backup
- `configInstance.js` - Singleton instance and convenience functions
- `__tests__/` - Tests, with real files in a temporary folder

## Configuration Flow

1. **Template**: `backend/crates/station/config.json`. The packaged app
   bundles it as `resources/config.json`.
2. **User config**: `electron-app/config.json` in development,
   `{userData}/configs/config.json` packaged. Created from the template on
   the first run.
3. **Version check**: `version.json` (next to `configs/` when packaged, in
   `electron-app/` in development) records the app version the user config
   came from. When the app version changes, the user config is backed up
   (`config.json.backup-<timestamp>`) and replaced by the new release's
   template, so a new release always starts from the configuration it ships
   with.
4. **Edits**: the Settings menu sends the whole file back (`save-config`).
5. **Backend**: started with `--config <user config>`.

## Functions

### `getConfigManager()`

Returns the singleton ConfigManager instance. Creates it on first call,
which runs the template copy and the version check.

### `readConfig()`

Reads and parses the user config.

### `writeConfig(configObject)`

Replaces the user config with `configObject`.

### `importConfig()`

Opens a file dialog for a JSON file. The file must be a JSON object; then
the current config is backed up and replaced by it.

## ConfigManager Methods

- `read(path?)` - Read and parse a config file (a JSON object)
- `write(config)` - Write the whole config, indented
- `resetToTemplate()` - Reset config to template
- `backup()` - Create timestamped backup
- `validate()` - Check that the config is a JSON object

## Dependencies

- `../utils/paths.js` - For resolving config, template and version paths
- `../utils/logger.js` - For logging operations
- `electron` - For file dialog (importConfig)

## Used By

- **`app/initialization.js`** - Initializes ConfigManager before starting the backend
- **`ipc/handlers.js`** - Exposes config operations via IPC (get-config, save-config, import-config)
- **`processes/backend.js`** - Reads `shutdown_grace_ms` to know how long a stopping backend may take
- **`menu/toolActions.js`** - Reads `logging.logging_path` for Open Logger Folder

## See Also

- ["../../README.md"](../../README.md) - General information about the app
- [\_\_tests\_\_/README.md](__tests__/README.md) - Automatic config manager tests
- [../ipc/README.md](../ipc/README.md) - IPC handlers that expose config operations
- [../utils/README.md](../utils/README.md) - Utility functions (path resolution)
