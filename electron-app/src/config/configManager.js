/**
 * @module config
 * @description The backend's JSON configuration file: created from the
 * template shipped with the app, replaced by a new release's template when
 * the app version changes, read and written as a whole.
 */

import fs from "fs";
import path from "path";
import { logger } from "../utils/logger.js";

/**
 * Whether `value` is a plain JSON object (not an array, not null).
 * @param {unknown} value
 * @returns {boolean}
 */
function isPlainObject(value) {
  return (
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value) &&
    Object.getPrototypeOf(value) === Object.prototype
  );
}

/**
 * Manages the user's copy of the backend configuration.
 * @class
 */
class ConfigManager {
  /**
   * Creates the manager and makes sure the user config exists and belongs
   * to this app version (see {@link ConfigManager#ensureConfigExists}).
   * @param {string} userConfigPath - The user's config.json.
   * @param {string} templatePath - The config.json shipped with the app.
   * @param {string} versionFilePath - version.json: the app version the user config came from.
   * @param {string} appVersion - The running app's version (package.json).
   */
  constructor(userConfigPath, templatePath, versionFilePath, appVersion) {
    this.userConfigPath = userConfigPath;
    this.templatePath = templatePath;
    this.versionFilePath = versionFilePath;
    this.appVersion = appVersion;

    this.ensureConfigExists();
  }

  /**
   * Creates the user config from the template on the first run, and
   * replaces it with the template when the app version changes, so a new
   * release always starts from the configuration it ships with. The
   * replaced config is backed up first.
   * @returns {void}
   * @throws {Error} If the template is needed and missing.
   */
  ensureConfigExists() {
    const dir = path.dirname(this.userConfigPath);
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true });
    }

    if (!fs.existsSync(this.userConfigPath)) {
      this.copyTemplate();
      logger.config.info(
        `Created config from template: ${this.userConfigPath}`,
      );
      this.writeVersion();
      return;
    }

    const storedVersion = this.readStoredVersion();
    if (storedVersion !== this.appVersion) {
      this.backup();
      this.copyTemplate();
      this.writeVersion();
      logger.config.info(
        `Config updated from template (from version ${storedVersion ?? "unknown"} to ${this.appVersion})`,
      );
    }
  }

  /**
   * The app version stored in version.json, or null if it is missing or unreadable.
   * @returns {string | null}
   */
  readStoredVersion() {
    try {
      const stored = JSON.parse(fs.readFileSync(this.versionFilePath, "utf-8"));
      return typeof stored?.version === "string" ? stored.version : null;
    } catch {
      return null;
    }
  }

  /** Writes the running app version to version.json. */
  writeVersion() {
    fs.writeFileSync(
      this.versionFilePath,
      `${JSON.stringify({ version: this.appVersion }, null, 2)}\n`,
      "utf-8",
    );
  }

  /** Copies the template over the user config. */
  copyTemplate() {
    if (!fs.existsSync(this.templatePath)) {
      throw new Error(`Template not found: ${this.templatePath}`);
    }
    fs.copyFileSync(this.templatePath, this.userConfigPath);
  }

  /**
   * Reads and parses a config file.
   * @param {string} [configPath] - Defaults to the user config.
   * @returns {Object} The parsed configuration.
   * @throws {Error} If the file cannot be read, is not JSON, or is not an object.
   */
  read(configPath = this.userConfigPath) {
    try {
      const config = JSON.parse(fs.readFileSync(configPath, "utf-8"));
      if (!isPlainObject(config)) {
        throw new Error("the configuration is not a JSON object");
      }
      return config;
    } catch (error) {
      logger.config.error("Error reading config:", error);
      throw new Error(`Failed to read config: ${error.message}`);
    }
  }

  /**
   * Replaces the user config with `config`. The backend refuses unknown
   * fields, so `config` must be the whole file as the backend expects it.
   * @param {Object} config - The configuration to write.
   * @returns {boolean} True when written.
   * @throws {Error} If `config` is not an object or the file cannot be written.
   */
  write(config) {
    try {
      if (!isPlainObject(config)) {
        throw new Error("the configuration is not a JSON object");
      }
      fs.writeFileSync(
        this.userConfigPath,
        `${JSON.stringify(config, null, 2)}\n`,
        "utf-8",
      );
      logger.config.info("Config written successfully");
      return true;
    } catch (error) {
      logger.config.error("Error writing config:", error);
      throw new Error(`Failed to write config: ${error.message}`);
    }
  }

  /**
   * Resets the user config to the template, losing every change.
   * @returns {boolean} True when reset.
   * @throws {Error} If the template is missing or cannot be copied.
   */
  resetToTemplate() {
    try {
      this.copyTemplate();
      logger.config.info("Config reset to template");
      return true;
    } catch (error) {
      logger.config.error("Error resetting config:", error);
      throw new Error(`Failed to reset config: ${error.message}`);
    }
  }

  /**
   * Copies the user config to `<config>.backup-<timestamp>`.
   * @returns {string} The backup's path.
   * @throws {Error} If the copy fails.
   */
  backup() {
    try {
      const timestamp = new Date().toISOString().replace(/[:.]/g, "-");
      const backupPath = `${this.userConfigPath}.backup-${timestamp}`;
      fs.copyFileSync(this.userConfigPath, backupPath);
      logger.config.info(`Config backed up to: ${backupPath}`);
      return backupPath;
    } catch (error) {
      logger.config.error("Error backing up config:", error);
      throw new Error(`Failed to backup config: ${error.message}`);
    }
  }

  /**
   * Checks that the user config is a JSON object. Which fields it may hold
   * is up to the backend, which refuses the file when it does not fit.
   * @returns {{valid: boolean, error?: string}}
   */
  validate() {
    try {
      this.read();
      return { valid: true };
    } catch (error) {
      return { valid: false, error: error.message };
    }
  }
}

export { ConfigManager, isPlainObject };
