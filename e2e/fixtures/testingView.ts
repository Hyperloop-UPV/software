// What several tests do in Testing View.

import { expect, type ElectronApplication, type Page } from "@playwright/test";

/** The header button that shows the active workspace and opens the list. */
export const switcher = (page: Page, active: string) =>
  page.locator("header").getByRole("button", { name: active });

/** Adds a workspace from a window that is in Workspace 1. */
export async function addWorkspace(page: Page, name: string) {
  await switcher(page, "Workspace 1").click();
  await page.getByRole("menuitem", { name: "Add workspace" }).click();
  await page.getByLabel("Name").fill(name);
  await page.getByRole("button", { name: "Create Workspace" }).click();
  await expect(switcher(page, name)).toBeVisible();
}

/** Opens another Testing window, as Window > New Testing Window does. */
export async function openSecondWindow(app: ElectronApplication) {
  const opened = app.waitForEvent("window");
  await app.evaluate(({ app }) => {
    app.emit("new-testing-window");
  });
  const page = await opened;
  await expect(page.getByTestId("mode-badge")).toHaveAttribute(
    "data-mode",
    "active",
    { timeout: 15_000 },
  );
  return page;
}
