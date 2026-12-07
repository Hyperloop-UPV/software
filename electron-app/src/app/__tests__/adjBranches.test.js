import { describe, expect, it, vi } from "vitest";
import {
  ADJ_REFS_URL,
  fetchAdjBranches,
  getAdjBranches,
  parseBranches,
} from "../adjBranches.js";

const SHA = "a".repeat(40);

/** One pkt-line: its length in 4 hex digits, its own 4 bytes included. */
const pkt = (text) => {
  const length = new TextEncoder().encode(text).length + 4;
  return length.toString(16).padStart(4, "0") + text;
};

/** A ref advertisement like the one GitHub sends for `refs`. */
const advertisement = (refs) =>
  new TextEncoder().encode(
    pkt("# service=git-upload-pack\n") +
      "0000" +
      refs
        .map((ref, i) =>
          pkt(
            i === 0
              ? `${SHA} ${ref}\0multi_ack side-band-64k symref=HEAD:refs/heads/main\n`
              : `${SHA} ${ref}\n`,
          ),
        )
        .join("") +
      "0000",
  );

/** A fetch answer carrying `bytes`. */
const answer = (bytes, status = 200) => ({
  ok: status >= 200 && status < 300,
  status,
  arrayBuffer: async () => bytes.buffer,
});

describe("parseBranches", () => {
  it("keeps only the branches, sorted, without HEAD, tags or pull requests", () => {
    expect(
      parseBranches(
        advertisement([
          "HEAD",
          "refs/heads/software",
          "refs/heads/adjv3-software",
          "refs/heads/feature/new-boards",
          "refs/pull/12/head",
          "refs/tags/v1",
          "refs/tags/v1^{}",
        ]),
      ),
    ).toEqual(["adjv3-software", "feature/new-boards", "software"]);
  });

  it("reads lengths in bytes, so a name with accents does not shift the rest", () => {
    expect(
      parseBranches(advertisement(["refs/heads/señal", "refs/heads/main"])),
    ).toEqual(["main", "señal"]);
  });

  it("returns no branches for an empty repository", () => {
    expect(parseBranches(advertisement([]))).toEqual([]);
  });

  it.each([
    ["a web page", new TextEncoder().encode("<!doctype html><html>")],
    [
      "another service",
      new TextEncoder().encode(pkt("# service=git-receive-pack\n") + "0000"),
    ],
    ["nothing", new Uint8Array()],
  ])("refuses %s", (_, bytes) => {
    expect(() => parseBranches(bytes)).toThrow("did not answer");
  });
});

describe("fetchAdjBranches", () => {
  it("asks the repository's git endpoint, with a timeout", async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(answer(advertisement(["refs/heads/main"])));

    await expect(fetchAdjBranches({ fetchImpl })).resolves.toEqual(["main"]);
    expect(fetchImpl).toHaveBeenCalledWith(ADJ_REFS_URL, {
      signal: expect.any(AbortSignal),
    });
  });

  it("fails when GitHub refuses", async () => {
    const fetchImpl = vi.fn().mockResolvedValue(answer(new Uint8Array(), 403));

    await expect(fetchAdjBranches({ fetchImpl })).rejects.toThrow("403");
  });
});

describe("getAdjBranches", () => {
  it("returns the branches", async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(answer(advertisement(["refs/heads/main"])));

    await expect(getAdjBranches({ fetchImpl })).resolves.toEqual({
      branches: ["main"],
      error: null,
    });
  });

  it("returns an empty list and the reason instead of throwing", async () => {
    const fetchImpl = vi.fn().mockRejectedValue(new TypeError("fetch failed"));

    await expect(getAdjBranches({ fetchImpl })).resolves.toEqual({
      branches: [],
      error: "fetch failed",
    });
  });
});
