/**
 * @module utils
 * @description Path utility functions for resolving application and resource paths.
 * Handles path resolution for both development and production environments.
 */

import { app } from "electron";
import path, { dirname } from "path";
import { fileURLToPath } from "url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);

/**
 * Gets the application root path (electron-app directory).
 * @returns {string} The absolute path to the application root directory.
 * @example
 * const appPath = getAppPath();
 * console.log(`App is located at: ${appPath}`);
 */
function getAppPath() {
  if (!app.isPackaged) {
    // Development: electron-app directory is 2 levels up from src/utils/paths.js
    return path.join(__dirname, "..", "..");
  }
  // Production: use app.getAppPath() which points to the app root
  return app.getAppPath();
}

/** Platform names in binary file names (`backend-linux-amd64`...). */
const OS_NAMES = {
  win32: "windows",
  darwin: "darwin",
  linux: "linux",
};

/** Architecture names in binary file names. */
const ARCH_NAMES = {
  x64: "amd64",
  arm64: "arm64",
};

/**
 * Gets the path to a platform-specific binary executable.
 * @param {string} name - The name of the binary (without extension or platform suffix).
 * @returns {string} The absolute path to the binary executable file.
 * @example
 * const backendPath = getBinaryPath("backend");
 * // Development: returns path like "electron-app/binaries/backend-windows-amd64.exe"
 * // Production: returns path like "resources/binaries/backend-windows-amd64.exe"
 */
function getBinaryPath(name) {
  const platform = process.platform;
  const ext = platform === "win32" ? ".exe" : "";
  const os = OS_NAMES[platform] || platform;
  const arch = ARCH_NAMES[process.arch] || process.arch;
  const filename = `${name}-${os}-${arch}${ext}`;

  if (!app.isPackaged) {
    return path.join(getAppPath(), "binaries", filename);
  }

  return path.join(process.resourcesPath, "binaries", filename);
}

/**
 * Gets the path to the user configuration file. In development,
 * CONTROL_STATION_CONFIG can name another one: the e2e tests use it to leave
 * the developer's alone.
 * @returns {string} The absolute path to the user's config.json file.
 * @example
 * const configPath = getUserConfigPath();
 * // Development: returns "electron-app/config.json"
 * // Production: returns "userData/configs/config.json"
 */
function getUserConfigPath() {
  if (!app.isPackaged) {
    return (
      process.env.CONTROL_STATION_CONFIG ||
      path.join(getAppPath(), "config.json")
    );
  }

  return path.join(app.getPath("userData"), "configs", "config.json");
}

/**
 * Working directory of the backend: the folder of the user config, so a
 * relative `logging.logging_path` (`.` by default) puts the recordings
 * next to it, in `<logging_path>/logger/`.
 * @returns {string}
 */
function getBackendWorkingDir() {
  return path.dirname(getUserConfigPath());
}

/**
 * The backend's cache folder, which holds the ADJ (`<cache>/adj`). It
 * follows `dirs::cache_dir()`, which the backend's `core::git` uses:
 * `%LocalAppData%` on Windows, `~/Library/Caches` on macOS, and
 * `$XDG_CACHE_HOME` (only if absolute) or `~/.cache` on Linux.
 * @param {{platform?: string, env?: Record<string, string | undefined>}} [options]
 * @returns {string}
 * @throws {Error} If the cache folder cannot be found.
 */
function getBackendCachePath({
  platform = process.platform,
  env = process.env,
} = {}) {
  const platformPath = platform === "win32" ? path.win32 : path.posix;
  let cacheDir;
  if (platform === "win32") {
    cacheDir = env.LocalAppData || env.LOCALAPPDATA;
  } else if (platform === "darwin") {
    if (env.HOME) cacheDir = platformPath.join(env.HOME, "Library", "Caches");
  } else if (
    env.XDG_CACHE_HOME &&
    platformPath.isAbsolute(env.XDG_CACHE_HOME)
  ) {
    cacheDir = env.XDG_CACHE_HOME;
  } else if (env.HOME) {
    cacheDir = platformPath.join(env.HOME, ".cache");
  }
  if (!cacheDir)
    throw new Error("The backend's user cache directory is not configured.");
  return platformPath.join(cacheDir, "hyperloop-control-station");
}

/**
 * Gets the path to the file that stores which app version the user config
 * came from (see `ConfigManager.ensureConfigExists`).
 * @returns {string} The absolute path to version.json.
 * @example
 * const versionPath = getVersionFilePath();
 * // Development: returns "electron-app/version.json"
 * // Production: returns "userData/version.json"
 */
function getVersionFilePath() {
  if (!app.isPackaged) {
    return path.join(path.dirname(getUserConfigPath()), "version.json");
  }

  return path.join(app.getPath("userData"), "version.json");
}

/**
 * Gets the path to the configuration template: the backend's config.json.
 * @returns {string} The absolute path to the template.
 * @example
 * const templatePath = getTemplatePath();
 * // Development: returns "../backend/crates/station/config.json"
 * // Production: returns "resources/config.json"
 */
function getTemplatePath() {
  if (!app.isPackaged) {
    return path.join(
      getAppPath(),
      "..",
      "backend",
      "crates",
      "station",
      "config.json",
    );
  }

  // Bundled by electron-builder's extraResources (package.json)
  return path.join(process.resourcesPath, "config.json");
}

export {
  getAppPath,
  getBinaryPath,
  getBackendCachePath,
  getBackendWorkingDir,
  getTemplatePath,
  getUserConfigPath,
  getVersionFilePath,
};
