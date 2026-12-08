import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import {
  chartOption,
  openBoard,
  openComparedSession,
  openSession,
  SIGNALS,
  sidebar,
} from "./helpers";

test("comparator is a third mode that asks for the two sessions", async ({
  page,
}) => {
  await page.goto("/#/normal");
  await expect(
    page.getByRole("button", { name: /^(Comparator|Normal|Simple)$/ }),
  ).toHaveText(["Comparator", "Normal", "Simple"]);
  await page.getByRole("button", { name: "Comparator", exact: true }).click();
  await expect(page).toHaveURL(/#\/comparator$/);
  await expect(
    page.getByRole("heading", { name: "Open a logging session" }),
  ).toBeVisible();

  await openSession(page);
  await expect(
    page.getByRole("heading", { name: "Open a session to compare" }),
  ).toBeVisible();
  await expect(page.getByText("Session A is demo.")).toBeVisible();

  // The sidebar only picks what to compare here: no plot actions.
  await openBoard(page);
  await sidebar(page).getByText("velocity", { exact: true }).click();
  await expect(page.getByText("1 measurement selected")).toHaveCount(0);
  await sidebar(page)
    .getByText("velocity", { exact: true })
    .click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "New Plot" })).toHaveCount(0);
  await expect(
    page.getByRole("menuitemcheckbox", { name: "Selected" }),
  ).toBeVisible();
});

test("session B is opened from a folder and can be closed", async ({
  page,
}) => {
  // A real folder on disk, picked through the page's own folder input.
  const folder = test.info().outputPath("other");
  await mkdir(join(folder, "data", "LCU"), { recursive: true });
  for (const [index, name] of SIGNALS.entries())
    await writeFile(
      join(folder, "data", "LCU", `${name}.csv`),
      `0,LCU,backend,${index + 1}\n50000,LCU,backend,${index + 3}\n100000,LCU,backend,${index + 2}`,
    );

  await page.goto("/#/comparator");
  await openSession(page);
  await page.getByLabel("Session B folder").setInputFiles(folder);

  await expect(page.getByLabel("Session A: demo")).toBeVisible();
  await expect(page.getByLabel("Session B: other")).toBeVisible();
  await expect(page.locator("header")).toContainText("A · demo vs B · other");
  await expect(
    page.getByRole("heading", { name: "Choose what to compare" }),
  ).toBeVisible();

  await page.getByRole("button", { name: "Close session B" }).click();
  await expect(
    page.getByRole("heading", { name: "Open a session to compare" }),
  ).toBeVisible();
});

test("a folder without measurements is not taken as session B", async ({
  page,
}) => {
  await page.goto("/#/comparator");
  await openSession(page);
  await page.evaluate(async () => {
    const modulePath = "/src/store/store.ts";
    const { useStore } = await import(/* @vite-ignore */ modulePath);
    await useStore.getState().openComparedSession([
      {
        name: "notes.txt",
        webkitRelativePath: "empty/notes.txt",
        text: async () => "",
      },
    ]);
  });
  await expect(
    page.getByText("No logger_settings.json or CSV data was found"),
  ).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "Open a session to compare" }),
  ).toBeVisible();

  // Session B stays in place when another session A is opened.
  await openComparedSession(page);
  await openSession(page, "another-session");
  await expect(page.getByLabel("Session B: other")).toBeVisible();
});

// The desktop app's bridge, serving two folders: /logs/demo and /logs/other,
// whose values are one unit higher. The native dialog always picks the latter.
async function stubElectronBridge(page: Page) {
  await page.addInitScript(() => {
    const names = ["velocity", "position", "temperature"];
    const folderOf = (dir: string) => dir.split("/").pop()!;
    (window as unknown as { electronAPI: unknown }).electronAPI = {
      switchView: async (view: string) => view,
      selectFolder: async () => "/logs/other",
      listSessionFiles: async (dir: string) => ({
        folderName: folderOf(dir),
        entries: names.map((name) => `data/LCU/${name}.csv`),
      }),
      readSessionFile: async (dir: string, relative: string) => {
        const name = relative.split("/").pop()!.replace(".csv", "");
        const index = names.indexOf(name) + (folderOf(dir) === "other" ? 1 : 0);
        return `0,LCU,backend,${index}\n50000,LCU,backend,${index + 2}\n100000,LCU,backend,${index + 1}`;
      },
    };
  });
}

test("in the desktop app session B is browsed for and then offered as recent", async ({
  page,
}) => {
  await stubElectronBridge(page);
  await page.goto("/#/comparator");
  await openSession(page);
  await expect(
    page.getByRole("region", { name: "Recent sessions", exact: true }),
  ).toHaveCount(0);

  await page.getByRole("button", { name: "Browse…", exact: true }).click();
  await expect(page.getByLabel("Session B: other")).toBeVisible();

  await page.getByRole("button", { name: "Close session B" }).click();
  const recent = page.getByRole("region", {
    name: "Recent sessions",
    exact: true,
  });
  await expect(recent).toContainText("/logs/other");
  await recent
    .getByRole("button", { name: "Compare with other", exact: true })
    .click();
  await expect(page.getByLabel("Session B: other")).toBeVisible();
  // Session A is untouched by all of it.
  await expect(page.getByLabel("Session A: demo")).toBeVisible();
});

test("the sidebar picks the measurements to compare", async ({ page }) => {
  await page.goto("/#/comparator");
  await openSession(page);
  await openComparedSession(page, "other", ["velocity", "position"]);
  await openBoard(page);
  await sidebar(page).getByText("velocity", { exact: true }).click();
  await sidebar(page).getByText("temperature", { exact: true }).click();

  const cards = page.getByRole("region", { name: /^Comparison of / });
  await expect(cards).toHaveCount(2);
  await expect(cards.nth(0)).toContainText("LCU / velocity");
  await expect(
    page.getByRole("region", { name: "Comparison of LCU/temperature" }),
  ).toContainText("Not recorded in session B.");
  await expect(page.locator("header")).toContainText("2 selected");

  // The selection is the Comparator's own: Normal's dashboard has none.
  await page.getByRole("button", { name: "Normal", exact: true }).click();
  await expect(page.locator("header")).toContainText("0 selected");
  await page.getByRole("button", { name: "Comparator", exact: true }).click();
  await expect(cards).toHaveCount(2);

  // Clearing, or opening another session A, starts the comparison over.
  await page.getByRole("button", { name: "Clear selection" }).click();
  await expect(
    page.getByRole("heading", { name: "Choose what to compare" }),
  ).toBeVisible();
  await sidebar(page).getByText("velocity", { exact: true }).click();
  await expect(cards).toHaveCount(1);
  await openSession(page, "another-session");
  await expect(
    page.getByRole("heading", { name: "Choose what to compare" }),
  ).toBeVisible();
});

test("each measurement draws session A solid and session B dashed", async ({
  page,
}) => {
  await page.goto("/#/comparator");
  await openSession(page);
  await openComparedSession(page, "other", ["velocity", "position"]);
  await openBoard(page);
  await sidebar(page).getByText("velocity", { exact: true }).click();
  await sidebar(page).getByText("temperature", { exact: true }).click();

  const velocity = page.getByRole("region", {
    name: "Comparison of LCU/velocity",
  });
  await expect(velocity.getByLabel("Interactive signal chart")).toBeVisible();
  await expect
    .poll(async () => (await chartOption(page)).seriesLengths)
    .toEqual([3, 3]);
  const chart = await chartOption(page);
  expect(chart.seriesNames).toEqual(["A / velocity", "B / velocity"]);
  expect(chart.lineTypes).toEqual(["solid", "dashed"]);
  // Both sessions counted from their own start: 0 to 100 s.
  expect(chart.xExtent[0]).toBeLessThanOrEqual(0);
  expect(chart.xExtent[1]).toBeGreaterThanOrEqual(100);

  // Session B has no temperature: only A is drawn, and the card says why.
  await expect
    .poll(
      async () =>
        (await chartOption(page, "Interactive signal chart", 1)).seriesNames,
    )
    .toEqual(["A / temperature"]);

  // Zooming one chart zooms the other.
  const box = (await velocity
    .getByLabel("Interactive signal chart")
    .boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, -600);
  await expect
    .poll(async () => {
      const [from, to] = (
        await chartOption(page, "Interactive signal chart", 1)
      ).xExtent;
      return to - from;
    })
    .toBeLessThan(100);
});

test("session B can be shifted in time", async ({ page }) => {
  await page.goto("/#/comparator");
  await openSession(page);
  await openComparedSession(page);
  await openBoard(page);
  await sidebar(page).getByText("velocity", { exact: true }).click();
  await expect(page.getByLabel("Interactive signal chart")).toBeVisible();
  await expect
    .poll(async () => (await chartOption(page)).seriesLengths)
    .toEqual([3, 3]);

  // B now runs from 30 to 130 s, past the end of A.
  const shift = page.getByLabel("Session B time shift in ms");
  await shift.fill("30000");
  await expect
    .poll(async () => (await chartOption(page)).xExtent[1])
    .toBeGreaterThanOrEqual(130);

  await page
    .getByRole("button", { name: "Reset session B time shift" })
    .click();
  await expect(shift).toHaveValue("0");
  await expect
    .poll(async () => (await chartOption(page)).xExtent[1])
    .toBeLessThan(130);

  // The shift belongs to the pair: another session B starts unshifted.
  await shift.fill("-5000");
  await openComparedSession(page, "third");
  await expect(page.getByLabel("Session B: third")).toBeVisible();
  await expect(shift).toHaveValue("0");
});

test("session B lines up on an order sent in both sessions", async ({
  page,
}) => {
  await page.goto("/#/comparator");
  // Order 7 reached LCU 30 s into A and 40 s into B; only B sent order 9.
  await openSession(page, "demo", "30000,backend,LCU,7,{}");
  await openComparedSession(
    page,
    "other",
    SIGNALS,
    "40000,backend,LCU,7,{}\n45000,backend,LCU,9,{}",
  );
  await openBoard(page);
  await sidebar(page).getByText("velocity", { exact: true }).click();
  await expect(page.getByLabel("Interactive signal chart")).toBeVisible();

  await page.getByLabel("Align session B on an order").click();
  await expect(page.getByRole("option")).toHaveText(["Order 7 → LCU"]);
  await page.getByRole("option", { name: "Order 7 → LCU" }).click();
  const shift = page.getByLabel("Session B time shift in ms");
  await expect(shift).toHaveValue("-10000");
  // B now runs from −10 to 90 s: 110 s from the first sample to the last.
  await expect
    .poll(async () => {
      const [from, to] = (await chartOption(page)).xExtent;
      return to - from;
    })
    .toBeGreaterThanOrEqual(110);

  // A shift typed by hand takes over from the order.
  await shift.fill("2500");
  await expect(page.getByLabel("Align session B on an order")).toContainText(
    "Align on order",
  );
  await expect(shift).toHaveValue("2500");
});

test("window statistics set A, B and A − B side by side", async ({ page }) => {
  await page.goto("/#/comparator");
  await openSession(page);
  await openComparedSession(page);
  await openBoard(page);
  await sidebar(page).getByText("velocity", { exact: true }).click();

  // velocity is 0, 2, 1 in A and 1, 3, 2 in B.
  const rows = page
    .getByRole("region", { name: "Window statistics" })
    .getByRole("rowgroup", { name: "Statistics of LCU/velocity" })
    .getByRole("row");
  await expect(rows.nth(0).getByRole("cell")).toHaveText([
    "3",
    "0",
    "2",
    "1",
    "0.816497",
  ]);
  await expect(rows.nth(1).getByRole("cell")).toHaveText([
    "3",
    "1",
    "3",
    "2",
    "0.816497",
  ]);
  await expect(rows.nth(2).getByRole("cell")).toHaveText([
    "—",
    "-1",
    "-1",
    "-1",
    "0",
  ]);

  // Shifted 50 s later, B keeps all its samples in view: the window is the
  // whole axis, which now spans 150 s.
  await page.getByLabel("Session B time shift in ms").fill("50000");
  await expect(rows.nth(1).getByRole("cell").first()).toHaveText("3");
  await expect(
    page.getByRole("region", { name: "Window statistics" }),
  ).toContainText("150 s visible");
});

test("A − B is drawn as a third curve on an axis of its own", async ({
  page,
}) => {
  await page.goto("/#/comparator");
  await openSession(page);
  await openComparedSession(page);
  await openBoard(page);
  await sidebar(page).getByText("velocity", { exact: true }).click();
  await expect(page.getByLabel("Interactive signal chart")).toBeVisible();
  await expect
    .poll(async () => (await chartOption(page)).seriesLengths)
    .toEqual([3, 3]);

  await page.getByLabel("Show A − B").check();
  await expect
    .poll(async () => (await chartOption(page)).seriesNames)
    .toEqual(["A / velocity", "B / velocity", "A − B / velocity"]);
  const chart = await chartOption(page);
  // velocity is 0, 2, 1 in A and 1, 3, 2 in B, at the same instants.
  expect(chart.seriesValues[2]).toEqual([-1, -1, -1]);
  expect(chart.yAxisCount).toBe(2);

  await page.getByLabel("Show A − B").uncheck();
  await expect
    .poll(async () => (await chartOption(page)).seriesNames)
    .toEqual(["A / velocity", "B / velocity"]);
});
