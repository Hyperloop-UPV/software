import type { ElectronApplication, Page } from "@playwright/test";
import { expect, test } from "../../fixtures/electron";
import {
  addWorkspace,
  openSecondWindow,
  switcher,
} from "../../fixtures/testingView";

const testingWindows = (app: ElectronApplication) =>
  app
    .windows()
    .filter((window) => window.url().includes("/testing-view/index.html"));

/** The size of the window of `page`, without its frame. */
const contentWidth = (page: Page) => page.evaluate(() => window.innerWidth);

test("saving the settings opens the backend and every window again", async ({
  app,
  page,
}) => {
  test.setTimeout(90_000);
  const other = await openSecondWindow(app);
  await addWorkspace(page, "Brakes");
  await addWorkspace(other, "Levitation");
  const otherWindow = await app.browserWindow(other);
  await otherWindow.evaluate((window) => window.setSize(900, 700));
  await expect.poll(() => contentWidth(other)).toBeLessThan(1000);

  const closed = [page, other].map((window) =>
    window.waitForEvent("close", { timeout: 45_000 }),
  );
  await other
    .locator('[data-sidebar="menu-button"]', { hasText: "Settings" })
    .click();
  await other.getByRole("button", { name: "Save Changes" }).click();

  // Every window says so, not only the one that saved
  for (const window of [page, other])
    await expect(
      window.getByRole("heading", { name: "Restarting" }),
    ).toBeVisible();
  await Promise.all(closed);

  // Straight to the same view, without the selector
  await expect.poll(() => testingWindows(app).length).toBe(2);
  const reopened = testingWindows(app);
  for (const window of reopened)
    await expect(window.getByTestId("mode-badge")).toHaveAttribute(
      "data-mode",
      "active",
      { timeout: 15_000 },
    );

  // Each one with its own workspace and size
  const [first, second] = (await switcher(reopened[0], "Brakes").isVisible())
    ? reopened
    : reopened.toReversed();
  await expect(switcher(first, "Brakes")).toBeVisible();
  await expect(switcher(second, "Levitation")).toBeVisible();
  expect(await contentWidth(second)).toBeLessThan(1000);
});
