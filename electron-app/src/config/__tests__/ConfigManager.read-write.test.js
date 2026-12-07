import fs from "fs";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { ConfigManager } from "../configManager.js";
import { makeConfigDir } from "./helpers.js";

describe("ConfigManager - Read and write", () => {
  let paths;
  let manager;

  beforeEach(() => {
    paths = makeConfigDir({ tcp: { boards: ["LCU"] }, sntp: false });
    manager = new ConfigManager(
      paths.user,
      paths.template,
      paths.version,
      "1.0.0",
    );
  });

  afterEach(() => paths.cleanup());

  it("reads the user config", () => {
    expect(manager.read()).toEqual({ tcp: { boards: ["LCU"] }, sntp: false });
  });

  it("reads another file", () => {
    const other = `${paths.dir}/other.json`;
    fs.writeFileSync(other, JSON.stringify({ tcp: { boards: [] } }));

    expect(manager.read(other)).toEqual({ tcp: { boards: [] } });
  });

  it.each([
    ["invalid JSON", "{ tcp: "],
    ["an array", "[]"],
    ["null", "null"],
  ])("refuses %s", (_, content) => {
    fs.writeFileSync(paths.user, content);

    expect(() => manager.read()).toThrow("Failed to read config");
  });

  it("writes the whole config, indented", () => {
    const config = {
      tcp: { boards: ["PCU"], keep_alive_ms: 0 },
      event: { queues: { orders: 64 } },
    };

    expect(manager.write(config)).toBe(true);
    expect(fs.readFileSync(paths.user, "utf-8")).toBe(
      `${JSON.stringify(config, null, 2)}\n`,
    );
  });

  it.each([[null], [[]], ["text"]])("refuses to write %j", (config) => {
    expect(() => manager.write(config)).toThrow("Failed to write config");
    expect(manager.read()).toEqual({ tcp: { boards: ["LCU"] }, sntp: false });
  });
});
