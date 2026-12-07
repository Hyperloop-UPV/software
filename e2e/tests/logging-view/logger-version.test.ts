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
