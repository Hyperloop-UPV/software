# Tests (`__tests__/`)

Tests for the configuration module, with Vitest. They use real files in a
temporary folder (`helpers.js`), not a mocked filesystem.

## Test Files

- `ConfigManager.initialization.test.js` - First run (template copy), and the
  version check: the user config is replaced by the new release's template,
  after a backup, when the app version changes
- `ConfigManager.read-write.test.js` - Reading and writing config.json
- `ConfigManager.utilities.test.js` - Reset to template, backup, validation
- `helpers.js` - Temporary config folders

## Running Tests

```sh
pnpm test
```

## See Also

- [../configManager.js](../configManager.js) - Implementation being tested
- [../configInstance.js](../configInstance.js) - Singleton wrapper
