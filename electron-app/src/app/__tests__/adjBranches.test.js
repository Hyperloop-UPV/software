import { describe, expect, it, vi } from "vitest";
import {
  ADJ_BRANCHES_URL,
  fetchAdjBranches,
  getAdjBranches,
  nextPage,
} from "../adjBranches.js";

/** A fetch answer like GitHub's. */
const answer = (branches, link = null, status = 200) => ({
  ok: status >= 200 && status < 300,
  status,
  headers: { get: (name) => (name === "link" ? link : null) },
  json: async () => branches.map((name) => ({ name })),
});

describe("nextPage", () => {
  it("finds the next page in a Link header", () => {
    expect(
      nextPage(
        '<https://api.github.com/x?page=2>; rel="next", <https://api.github.com/x?page=3>; rel="last"',
      ),
    ).toBe("https://api.github.com/x?page=2");
  });

  it.each([null, '<https://api.github.com/x?page=1>; rel="prev"'])(
    "finds none in %j",
    (header) => {
      expect(nextPage(header)).toBeNull();
    },
  );
});

describe("fetchAdjBranches", () => {
  it("follows every page and returns the names sorted and without repeats", async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValueOnce(
        answer(["software", "main"], '<https://next.page>; rel="next"'),
      )
      .mockResolvedValueOnce(answer(["adjv3-software", "main"]));

    await expect(fetchAdjBranches({ fetchImpl })).resolves.toEqual([
      "adjv3-software",
      "main",
      "software",
    ]);
    expect(fetchImpl).toHaveBeenNthCalledWith(
      1,
      ADJ_BRANCHES_URL,
      expect.objectContaining({ signal: expect.any(AbortSignal) }),
    );
    expect(fetchImpl).toHaveBeenNthCalledWith(
      2,
      "https://next.page",
      expect.anything(),
    );
  });

  it("stops after a bounded number of pages", async () => {
    const fetchImpl = vi
      .fn()
      .mockResolvedValue(answer(["main"], '<https://again>; rel="next"'));

    await fetchAdjBranches({ fetchImpl });

    expect(fetchImpl).toHaveBeenCalledTimes(10);
  });

  it("fails when GitHub refuses", async () => {
    const fetchImpl = vi.fn().mockResolvedValue(answer([], null, 403));

    await expect(fetchAdjBranches({ fetchImpl })).rejects.toThrow("403");
  });
});

describe("getAdjBranches", () => {
  it("returns the branches", async () => {
    const fetchImpl = vi.fn().mockResolvedValue(answer(["main"]));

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
