import fs from "fs";
import os from "os";
import path from "path";

/** A fresh folder with a template config.json, removed by the returned cleanup. */
export function makeConfigDir(template = { tcp: { boards: ["LCU", "PCU"] } }) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "config-manager-"));
  const paths = {
    dir,
    template: path.join(dir, "template.json"),
    user: path.join(dir, "configs", "config.json"),
    version: path.join(dir, "version.json"),
  };
  fs.writeFileSync(paths.template, JSON.stringify(template));
  return {
    ...paths,
    cleanup: () => fs.rmSync(dir, { recursive: true, force: true }),
  };
}

/** The files in `dir` whose name starts with `prefix`. */
export function filesStartingWith(dir, prefix) {
  return fs.readdirSync(dir).filter((name) => name.startsWith(prefix));
}
