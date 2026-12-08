import { expect, test, type Page } from "@playwright/test";
import {
  chartOption,
  gotoNormal,
  mockAdj,
  openBoard,
  openSession,
  plotSignals,
  sidebar,
  V2_SETTINGS,
} from "./helpers";

// Opening a session folds the Session group; its details are inside.
const unfoldSession = (page: Page) =>
  page
    .locator('[data-slot="collapsible-trigger"]', { hasText: /^Session/ })
    .click();

// A version 2 session with one measurement, LCU's fixed_vbat, logged as `csv`.
async function openMeasurement(page: Page, csv: string) {
  await page.evaluate(
    async ({ csv, settings }) => {
      const modulePath = "/src/store/store.ts";
      const { useStore } = await import(/* @vite-ignore */ modulePath);
      await useStore.getState().openSession([
        {
          name: "fixed_vbat.csv",
          webkitRelativePath: "rust-session/data/LCU/fixed_vbat.csv",
          text: async () => csv,
        },
        {
          name: "logger_settings.json",
          webkitRelativePath: "rust-session/logger_settings.json",
          text: async () => JSON.stringify(settings),
        },
      ]);
    },
    { csv, settings: V2_SETTINGS },
  );
}

test("a session shows the logger version that wrote it", async ({ page }) => {
  await mockAdj(page);
  await gotoNormal(page);

  // The Go backend wrote no version: its sessions are version 1.
  await openSession(page, "go-session", undefined, {
    ...V2_SETTINGS,
    logger_version: undefined,
  });
  await unfoldSession(page);
  await expect(page.getByText("Logger v1")).toBeVisible();

  await openSession(page, "rust-session", undefined, V2_SETTINGS);
  await unfoldSession(page);
  await expect(page.getByText("Logger v2")).toBeVisible();
});

test("orders of a version 2 log carry their own name and parameters", async ({
  page,
}) => {
  // No ADJ: the name and the parameter aliases come from order.csv alone.
  await mockAdj(page);
  await gotoNormal(page);
  await openSession(
    page,
    "rust-session",
    [
      `1500,backend,LCU,802,Set Fixed VBAT,"[{""id"":822,""alias"":""fixed_vbat"",""value"":12.5}]",2026-11-27T15-31-06+01:00`,
      // The broadcast fault goes to every board and has no parameters.
      "3000,backend,all,0,Fault,[],2026-11-27T15-31-08+01:00",
    ].join("\n"),
    V2_SETTINGS,
  );

  await page.getByRole("button", { name: "Orders" }).click();
  const orders = page.getByRole("dialog", { name: "Orders" });
  await expect(
    orders.getByText("2 command events across 2 routes"),
  ).toBeVisible();
  // The first order is the one detailed under the timeline.
  await expect(orders.getByText("Set Fixed VBAT")).toBeVisible();
  await expect(
    orders.getByText("backend → LCU · fixed_vbat: 12.5"),
  ).toBeVisible();
});

test("the orders timeline shows when an order was sent", async ({ page }) => {
  await mockAdj(page);
  await gotoNormal(page);
  const sentAt = () =>
    page.getByRole("dialog", { name: "Orders" }).getByText(/^Sent /);

  // Version 1 logs the time as RFC 3339, in summer time here.
  await openSession(
    page,
    "go-session",
    "30000,backend,LCU,7,{},2026-07-15T15:30:05+02:00",
  );
  await page.getByRole("button", { name: "Orders" }).click();
  await expect(sentAt()).toHaveText("Sent 2026-07-15 15:30:05 UTC+02:00");
  await page.keyboard.press("Escape");

  // Version 2 writes dashes between hours, minutes and seconds, as its
  // folder names do; the time keeps the zone it was recorded in.
  await openSession(
    page,
    "rust-session",
    "1500,backend,LCU,801,Stop,[],2026-11-27T15-31-06+01:00",
    V2_SETTINGS,
  );
  await page.getByRole("button", { name: "Orders" }).click();
  await expect(sentAt()).toHaveText("Sent 2026-11-27 15:31:06 UTC+01:00");
});

test("NaN and infinite samples are gaps, not states", async ({ page }) => {
  await mockAdj(page);
  await gotoNormal(page);
  // Rust writes inf and NaN; Go wrote +Inf. None of them is a state name.
  await openMeasurement(
    page,
    [
      "0,LCU,backend,1",
      "100,LCU,backend,inf",
      "200,LCU,backend,NaN",
      "300,LCU,backend,+Inf",
      "400,LCU,backend,3",
    ].join("\n"),
  );
  await plotSignals(page, ["fixed_vbat"]);

  // Only the two finite samples are drawn, on a numeric line.
  await expect
    .poll(async () => (await chartOption(page)).seriesValues)
    .toEqual([[1, 3]]);
});

test("a quoted state with a comma in it is read whole", async ({ page }) => {
  await mockAdj(page);
  await gotoNormal(page);
  // The v2 logger quotes text holding a comma. Cut at the comma, both quoted
  // states would read as `"Idle` and become one.
  await openMeasurement(
    page,
    [
      '0,LCU,backend,"Idle, waiting"',
      "100,LCU,backend,Levitating",
      '200,LCU,backend,"Idle, ready"',
    ].join("\n"),
  );
  await plotSignals(page, ["fixed_vbat"]);

  // With no ADJ, each state gets the next code the first time it is seen.
  await expect
    .poll(async () => (await chartOption(page)).seriesValues)
    .toEqual([[0, 1, 2]]);
});

test("measurements are found by alias in an ADJ with numeric ids", async ({
  page,
}) => {
  // Newer ADJs number their measurements and name them in `alias`, which is
  // also what the v2 logger calls each CSV file.
  await mockAdj(page, {
    boards: {
      LCU: {
        LCU_measurements: [
          {
            id: 822,
            alias: "fixed_vbat",
            name: "Fixed VBAT",
            type: "float32",
            displayUnits: "V",
          },
        ],
      },
    },
  });
  await gotoNormal(page);
  await openMeasurement(page, "0,LCU,backend,24\n100,LCU,backend,25");
  await openBoard(page);

  // The row shows the ADJ's name and units instead of the bare file name.
  await expect(
    sidebar(page).getByText("Fixed VBAT", { exact: true }),
  ).toBeVisible();
  await expect(
    sidebar(page).getByText("float32", { exact: true }),
  ).toBeVisible();
  await expect(sidebar(page).getByText("V", { exact: true })).toBeVisible();
});
