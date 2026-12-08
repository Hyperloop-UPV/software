import fs from "fs";
import path from "path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { ConfigManager } from "../configManager.js";
import { filesStartingWith, makeConfigDir } from "./helpers.js";

describe("ConfigManager - Initialization and versions", () => {
  let paths;

  beforeEach(() => {
    paths = makeConfigDir();
  });

  afterEach(() => paths.cleanup());

  const create = (version = "1.0.0") =>
    new ConfigManager(paths.user, paths.template, paths.version, version);

  it("creates the folder, copies the template and records the version on the first run", () => {
    create("1.0.0");

    expect(JSON.parse(fs.readFileSync(paths.user, "utf-8"))).toEqual({
      tcp: { boards: ["LCU", "PCU"] },
    });
    expect(JSON.parse(fs.readFileSync(paths.version, "utf-8"))).toEqual({
      version: "1.0.0",
    });
  });

  it("keeps the user's config while the app version is the same", () => {
    create("1.0.0");
    fs.writeFileSync(paths.user, JSON.stringify({ tcp: { boards: ["VCU"] } }));

    create("1.0.0");

    expect(JSON.parse(fs.readFileSync(paths.user, "utf-8")).tcp.boards).toEqual(
      ["VCU"],
    );
  });

  it("replaces the config with the new release's template, after a backup, when the version changes", () => {
    create("1.0.0");
    fs.writeFileSync(paths.user, JSON.stringify({ tcp: { boards: ["VCU"] } }));

    create("1.1.0");

    expect(JSON.parse(fs.readFileSync(paths.user, "utf-8")).tcp.boards).toEqual(
      ["LCU", "PCU"],
    );
    expect(JSON.parse(fs.readFileSync(paths.version, "utf-8")).version).toBe(
      "1.1.0",
    );
    const dir = path.dirname(paths.user);
    const [backup] = filesStartingWith(dir, "config.json.backup-");
    expect(
      JSON.parse(fs.readFileSync(path.join(dir, backup), "utf-8")).tcp.boards,
    ).toEqual(["VCU"]);
  });

  it("treats a missing or unreadable version file as a different version", () => {
    create("1.0.0");
    fs.writeFileSync(paths.user, JSON.stringify({ tcp: { boards: ["VCU"] } }));
    fs.writeFileSync(paths.version, 'version = "1.0.0"');

    create("1.0.0");

    expect(JSON.parse(fs.readFileSync(paths.user, "utf-8")).tcp.boards).toEqual(
      ["LCU", "PCU"],
    );
  });

  it("throws if the template is missing on the first run", () => {
    fs.rmSync(paths.template);

    expect(() => create()).toThrow("Template not found");
  });

  it("throws, and keeps the user's config, if the template is missing on a version change", () => {
    create("1.0.0");
    fs.writeFileSync(paths.user, JSON.stringify({ tcp: { boards: ["VCU"] } }));
    fs.rmSync(paths.template);

    expect(() => create("1.1.0")).toThrow("Template not found");
    expect(JSON.parse(fs.readFileSync(paths.user, "utf-8")).tcp.boards).toEqual(
      ["VCU"],
    );
  });
});
