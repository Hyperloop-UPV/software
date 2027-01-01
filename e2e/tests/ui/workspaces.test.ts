import type { ElectronApplication, Page } from "@playwright/test";
import { expect, test } from "../../fixtures/electron";

// Each test opens the app more than once
test.describe.configure({ timeout: 90_000 });

/** The header button that shows the active workspace and opens the list. */
const switcher = (page: Page, active: string) =>
  page.locator("header").getByRole("button", { name: active });

async function addWorkspace(page: Page, name: string) {
  await switcher(page, "Workspace 1").click();
  await page.getByRole("menuitem", { name: "Add workspace" }).click();
  await page.getByLabel("Name").fill(name);
  await page.getByRole("button", { name: "Create Workspace" }).click();
  await expect(switcher(page, name)).toBeVisible();
}

/** Closes the main window, which quits the app, and waits for it to exit. */
async function closeApp(app: ElectronApplication, page: Page) {
  const exited = app.waitForEvent("close");
  const window = await app.browserWindow(page);
  // The app can exit before it answers
  await window.evaluate((window) => window.close()).catch(() => {});
  await exited;
}

test("a workspace and its charts are kept after closing the app", async ({
  launch,
}) => {
  const first = await launch();
  await addWorkspace(first.page, "Brakes");
  await first.page.getByTestId("add-chart-button").click();
  await closeApp(first.app, first.page);

  const second = await launch();
  await expect(switcher(second.page, "Brakes")).toBeVisible();
  await expect(second.page.getByTestId("chart")).toHaveCount(1);
});
