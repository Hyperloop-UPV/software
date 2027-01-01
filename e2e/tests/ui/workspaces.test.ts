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

async function openSecondWindow(app: ElectronApplication) {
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

test("windows share their workspaces and don't erase each other's", async ({
  launch,
}) => {
  const { app, page } = await launch();
  const other = await openSecondWindow(app);

  // Each window adds one: both must end up with the two, and with its own active
  await addWorkspace(page, "Brakes");
  await addWorkspace(other, "Levitation");
  await page.getByTestId("add-chart-button").click();
  await switcher(page, "Brakes").click();
  await expect(page.getByRole("menuitem", { name: "Levitation" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(switcher(other, "Levitation")).toBeVisible();

  await closeApp(app, page);

  const { page: reopened } = await launch();
  await switcher(reopened, "Brakes").click();
  await expect(
    reopened.getByRole("menuitem", { name: "Levitation" }),
  ).toBeVisible();
  await reopened.getByRole("menuitem", { name: "Brakes" }).click();
  await expect(reopened.getByTestId("chart")).toHaveCount(1);
});

test("a workspace is kept if the app is killed", async ({ launch }) => {
  test.skip(process.platform === "win32", "Windows has no process groups");

  const { app, page } = await launch();
  await addWorkspace(page, "Brakes");
  // The change is written to disk shortly after it is made
  await page.waitForTimeout(1_500);
  const exited = app.waitForEvent("close");
  // The whole group, backend included: nothing gets the chance to save
  process.kill(-app.process().pid!, "SIGKILL");
  await exited;

  const { page: reopened } = await launch();
  await expect(switcher(reopened, "Brakes")).toBeVisible();
});
