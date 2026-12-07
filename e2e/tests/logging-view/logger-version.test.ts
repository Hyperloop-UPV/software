import { expect, test, type Page } from "@playwright/test";
import { gotoNormal, mockAdj, openSession, V2_SETTINGS } from "./helpers";

// Opening a session folds the Session group; its details are inside.
const unfoldSession = (page: Page) =>
  page
    .locator('[data-slot="collapsible-trigger"]', { hasText: /^Session/ })
    .click();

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
