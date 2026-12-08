import { describe, expect, it } from "vitest";
import {
  DEFAULT_ADJ_BRANCH,
  backendArgs,
  normalizeLaunchOptions,
} from "../backendOptions.js";

describe("backendArgs", () => {
  it("passes the config and the branch, and propagates faults by default", () => {
    expect(
      backendArgs("/cfg/config.json", {
        adjBranch: "adjv3-software",
        disablePropagateFault: false,
      }),
    ).toEqual([
      "--config",
      "/cfg/config.json",
      "--adj-branch",
      "adjv3-software",
    ]);
  });

  it("adds --disable-propagate-fault when it is checked", () => {
    expect(
      backendArgs("/cfg/config.json", {
        adjBranch: "main",
        disablePropagateFault: true,
      }),
    ).toEqual([
      "--config",
      "/cfg/config.json",
      "--adj-branch",
      "main",
      "--disable-propagate-fault",
    ]);
  });
});

describe("normalizeLaunchOptions", () => {
  it("keeps valid options", () => {
    expect(
      normalizeLaunchOptions({
        adjBranch: "feature/new-boards_2.1",
        disablePropagateFault: true,
      }),
    ).toEqual({
      adjBranch: "feature/new-boards_2.1",
      disablePropagateFault: true,
    });
  });

  it.each([undefined, null, "main", 3])(
    "falls back to the defaults for %j",
    (raw) => {
      expect(normalizeLaunchOptions(raw)).toEqual({
        adjBranch: DEFAULT_ADJ_BRANCH,
        disablePropagateFault: false,
      });
    },
  );

  it.each(["", "--adj-dir", "-x", "main branch", "a;rm -rf", 42])(
    "refuses the branch %j, which could not be a branch or would read as a flag",
    (adjBranch) => {
      expect(normalizeLaunchOptions({ adjBranch }).adjBranch).toBe(
        DEFAULT_ADJ_BRANCH,
      );
    },
  );

  it("only disables fault propagation with a true boolean", () => {
    expect(
      normalizeLaunchOptions({ disablePropagateFault: "true" })
        .disablePropagateFault,
    ).toBe(false);
  });
});
