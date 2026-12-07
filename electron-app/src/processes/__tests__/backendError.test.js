import { describe, expect, it } from "vitest";
import {
  formatBackendError,
  formatLine,
  getHint,
  stripAnsi,
} from "../backendError.js";

// Lines as the backend prints them (tracing's default format, with colors).
const CONFIG_MISSING =
  "\x1b[2m2026-12-07T22:06:17.480283Z\x1b[0m \x1b[31mERROR\x1b[0m \x1b[2mstation\x1b[0m\x1b[2m:\x1b[0m stopping \x1b[3merror\x1b[0m\x1b[2m=\x1b[0mcould not read the configuration file /nonexistent.json: No such file or directory (os error 2)";
const UNKNOWN_FIELD =
  "2026-12-07T22:06:17.485341Z ERROR station: stopping error=the configuration file /cfg/config.json is not valid: unknown field `foo`, expected one of `tcp`, `udp` at line 1 column 26";

describe("stripAnsi", () => {
  it("removes color codes", () => {
    expect(stripAnsi(CONFIG_MISSING)).toBe(
      "2026-12-07T22:06:17.480283Z ERROR station: stopping error=could not read the configuration file /nonexistent.json: No such file or directory (os error 2)",
    );
  });
});

describe("formatLine", () => {
  it("lays out a tracing line with its level, target, message and fields", () => {
    expect(formatLine(stripAnsi(CONFIG_MISSING))).toBe(
      "[ERROR] station\n  stopping\n  error: could not read the configuration file /nonexistent.json: No such file or directory (os error 2)",
    );
  });

  it("returns other lines as they are", () => {
    expect(formatLine("thread 'main' panicked at src/main.rs:1:1")).toBe(
      "thread 'main' panicked at src/main.rs:1:1",
    );
  });
});

describe("getHint", () => {
  it.each([
    [stripAnsi(CONFIG_MISSING), "Config file not found"],
    [UNKNOWN_FIELD, "Config file has errors"],
    [
      'ERROR station: stopping error=the configuration does not fit the ADJ: TCP board "XYZ" is not declared in the ADJ',
      "Unknown TCP board",
    ],
    [
      "ERROR station: stopping error=could not get the ADJ (branch nope): clone failed",
      "ADJ not available",
    ],
    [
      "ERROR station: stopping error=could not open the UDP port: Cannot assign requested address (os error 99)",
      "Network address unavailable",
    ],
    [
      "ERROR station: stopping error=could not listen for HTTP on 127.0.0.1:4000: Address already in use (os error 98)",
      "Port already in use",
    ],
  ])("recognizes %s", (raw, message) => {
    expect(getHint(raw, formatBackendError(raw))).toMatch(
      new RegExp(`^${message}\\n\\n`),
    );
  });

  it("shows only the formatted output for an unknown error", () => {
    expect(getHint("something else", "formatted")).toBe("formatted");
  });
});
