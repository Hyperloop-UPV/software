import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { boardsUrl, getAdjBoards } from "../adjBoards.js";

const mocks = vi.hoisted(() => ({ cachePath: "" }));
vi.mock("../../utils/logger.js", () => ({
  logger: { electron: { warning: vi.fn() } },
}));
vi.mock("../../utils/paths.js", () => ({
  getBackendCachePath: () => mocks.cachePath,
}));

const boardsJson = (...names) =>
  JSON.stringify(
    Object.fromEntries(
      names.map((name) => [name, `boards/${name}/${name}.json`]),
    ),
  );

/** A fetch whose answer carries `text`. */
const answering = (text, status = 200) =>
  vi.fn(async () => ({
    ok: status >= 200 && status < 300,
    status,
    text: async () => text,
  }));

const offline = vi.fn(async () => {
  throw new TypeError("fetch failed");
});

beforeEach(async () => {
  mocks.cachePath = await mkdtemp(path.join(os.tmpdir(), "adj-boards-"));
  await mkdir(path.join(mocks.cachePath, "adj"));
  await writeFile(
    path.join(mocks.cachePath, "adj", "boards.json"),
    boardsJson("VCU", "BCU"),
  );
});

afterEach(async () => {
  await rm(mocks.cachePath, { recursive: true, force: true });
});

describe("getAdjBoards", () => {
  it("lists the boards of the branch, sorted", async () => {
    const fetchImpl = answering(boardsJson("PCU", "LCU"));
    await expect(
      getAdjBoards("control-station/CAR", { fetchImpl }),
    ).resolves.toEqual(["LCU", "PCU"]);
    expect(fetchImpl.mock.calls[0][0]).toBe(
      "https://raw.githubusercontent.com/Hyperloop-UPV/adj/refs/heads/control-station/CAR/boards.json",
    );
  });

  it.each([
    ["there is no internet", offline],
    ["GitHub refuses", answering("404: Not Found", 404)],
    ["the answer is not a list of boards", answering("[1]")],
    ["the answer is not JSON", answering("<html>")],
  ])("uses the downloaded ADJ when %s", async (_, fetchImpl) => {
    await expect(getAdjBoards("main", { fetchImpl })).resolves.toEqual([
      "BCU",
      "VCU",
    ]);
  });

  it("only reads the downloaded ADJ without a branch", async () => {
    const fetchImpl = answering(boardsJson("PCU"));
    await expect(getAdjBoards(undefined, { fetchImpl })).resolves.toEqual([
      "BCU",
      "VCU",
    ]);
    expect(fetchImpl).not.toHaveBeenCalled();
  });

  it("asks for the default branch when the name is not one", async () => {
    const fetchImpl = answering(boardsJson("PCU"));
    await getAdjBoards("--config /etc/passwd", { fetchImpl });
    expect(fetchImpl.mock.calls[0][0]).toBe(boardsUrl("adjv3-software"));
  });

  it("is empty when neither can be read", async () => {
    await rm(path.join(mocks.cachePath, "adj"), { recursive: true });
    await expect(getAdjBoards("main", { fetchImpl: offline })).resolves.toEqual(
      [],
    );
  });
});
