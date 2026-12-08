import { get } from "lodash";
import { describe, expect, it } from "vitest";
import backendConfigJson from "../../../../backend/crates/station/config.json";
import { getSettingsSchema } from "../constants/settingsSchema";
import type { ConfigData } from "../types/common/config";
import type { SettingField } from "../types/common/settings";
import { boardOptions, numberFieldError, withConfigValue } from "./settings";

/** The backend's example config.json: every field at its default. */
const backendConfig = backendConfigJson as unknown as ConfigData;

const fields = getSettingsSchema([]).flatMap((section) => section.fields);

/** Every leaf path of a config object (`a.b.c`). */
const leafPaths = (value: unknown, prefix = ""): string[] =>
  typeof value === "object" && value !== null && !Array.isArray(value)
    ? Object.entries(value).flatMap(([key, child]) =>
        leafPaths(child, prefix ? `${prefix}.${key}` : key),
      )
    : [prefix];

describe("settings schema", () => {
  it("uses the backend's defaults", () => {
    for (const field of fields.filter((f) => f.default !== undefined)) {
      expect({
        path: field.path,
        value: get(backendConfig, field.path),
      }).toEqual({
        path: field.path,
        value: field.default,
      });
    }
  });

  it("has a field for every setting of the backend but http.address", () => {
    const schemaPaths = new Set(fields.map((field) => field.path));
    const missing = leafPaths(backendConfig).filter(
      (path) => path !== "http.address" && !schemaPaths.has(path),
    );
    expect(missing).toEqual([]);
  });

  it("only has fields the backend knows", () => {
    const backendPaths = new Set(leafPaths(backendConfig));
    expect(
      fields
        .map((field) => field.path)
        .filter((path) => !backendPaths.has(path)),
    ).toEqual([]);
  });
});

describe("numberFieldError", () => {
  const field: SettingField = { label: "X", path: "x", type: "number" };
  const positive: SettingField = { ...field, min: 1 };

  it.each(["", "  ", "0", "42", " 7 "])("accepts %j", (text) => {
    expect(numberFieldError(text, field)).toBeNull();
  });

  it.each(["-1", "1.5", "1e3", "abc", "12a", "NaN"])("refuses %j", (text) => {
    expect(numberFieldError(text, field)).toMatch(/whole number/);
  });

  it("refuses numbers past the safe integers", () => {
    expect(numberFieldError("9007199254740993", field)).toBe("Too large.");
  });

  it("applies the minimum", () => {
    expect(numberFieldError("0", positive)).toBe("Must be at least 1.");
    expect(numberFieldError("1", positive)).toBeNull();
  });
});

describe("withConfigValue", () => {
  const config: ConfigData = { tcp: { boards: ["LCU"], keep_alive_ms: 50 } };

  it("sets a nested value without touching the original", () => {
    const next = withConfigValue(config, "event.queues.orders", 64);
    expect(next).toEqual({
      tcp: { boards: ["LCU"], keep_alive_ms: 50 },
      event: { queues: { orders: 64 } },
    });
    expect(config).toEqual({ tcp: { boards: ["LCU"], keep_alive_ms: 50 } });
  });

  it("removes the value when it is undefined, so the backend uses its default", () => {
    expect(withConfigValue(config, "tcp.keep_alive_ms", undefined)).toEqual({
      tcp: { boards: ["LCU"] },
    });
  });
});

describe("boardOptions", () => {
  it("offers the ADJ's boards and the configured ones, sorted, and flags those the ADJ lacks", () => {
    expect(boardOptions(["PCU", "LCU"], ["LCU", "OLD"])).toEqual({
      options: ["LCU", "OLD", "PCU"],
      unknown: ["OLD"],
    });
  });

  it("flags nothing before the ADJ's boards are known", () => {
    expect(boardOptions([], ["LCU"])).toEqual({
      options: ["LCU"],
      unknown: [],
    });
  });
});
