import fs from "fs";
import path from "path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { ConfigManager } from "../configManager.js";
import { filesStartingWith, makeConfigDir } from "./helpers.js";

describe("ConfigManager - Utilities", () => {
  let paths;
  let manager;

  beforeEach(() => {
    paths = makeConfigDir();
    manager = new ConfigManager(
      paths.user,
      paths.template,
      paths.version,
      "1.0.0",
    );
  });

  afterEach(() => paths.cleanup());

  it("resets the config to the template", () => {
    manager.write({ tcp: { boards: [] } });

    expect(manager.resetToTemplate()).toBe(true);
    expect(manager.read()).toEqual({ tcp: { boards: ["LCU", "PCU"] } });
  });

  it("fails to reset without a template", () => {
    fs.rmSync(paths.template);

    expect(() => manager.resetToTemplate()).toThrow("Failed to reset config");
  });

  it("backs up the config next to it", () => {
    const backupPath = manager.backup();

    expect(path.dirname(backupPath)).toBe(path.dirname(paths.user));
    expect(
      filesStartingWith(path.dirname(paths.user), "config.json.backup-"),
    ).toHaveLength(1);
    expect(JSON.parse(fs.readFileSync(backupPath, "utf-8"))).toEqual(
      manager.read(),
    );
  });

  it("fails to back up a missing config", () => {
    fs.rmSync(paths.user);

    expect(() => manager.backup()).toThrow("Failed to backup config");
  });

  it("validates a JSON object and refuses anything else", () => {
    expect(manager.validate()).toEqual({ valid: true });

    fs.writeFileSync(paths.user, "not json");

    expect(manager.validate().valid).toBe(false);
  });
});
