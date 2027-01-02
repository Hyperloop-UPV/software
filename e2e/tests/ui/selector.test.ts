import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { expect, test, waitForWindow } from "../../fixtures/electron";

const CONFIG_PATH = fileURLToPath(
  new URL("../../../electron-app/config.json", import.meta.url),
);

test("the selector starts at the default ADJ branch, with faults propagated", async ({
  selector,
}) => {
  const { page } = selector;
  await expect(page.locator("#adj-branch")).toHaveValue("adjv3-software");
  await expect(page.locator("#disable-propagate-fault")).not.toBeChecked();
});

test("the ADJ branch field lists, filters and takes a typed branch", async ({
  selector,
}) => {
  // A <select> or <datalist> opens an OS popup, which never showed in this
  // frameless, transparent window: the list is drawn in the page.
  const { page } = selector;
  const field = page.getByRole("combobox", { name: "ADJ branch" });
  const list = page.getByRole("listbox", { name: "ADJ branches" });
  // Online the list comes from GitHub; offline it still offers the default.
  const option = list.getByRole("option", {
    name: "adjv3-software",
    exact: true,
  });

  await field.click();
  await expect(list).toBeVisible();
  await expect(option).toHaveAttribute("aria-selected", "true");

  // Typing filters; Enter takes the highlighted match.
  await field.fill("adjv3-soft");
  await expect(option).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(list).toBeHidden();
  await expect(field).toHaveValue("adjv3-software");

  // A branch that is not listed is taken as typed.
  await field.fill("e2e-unlisted-branch");
  await expect(list).toContainText("No branch matches");
  await page.keyboard.press("Enter");
  await expect(field).toHaveValue("e2e-unlisted-branch");

  // Escape closes the list and drops what was being typed.
  await field.fill("something-else");
  await page.keyboard.press("Escape");
  await expect(list).toBeHidden();
  await expect(field).toHaveValue("e2e-unlisted-branch");

  // Picked with the mouse.
  await field.click();
  await option.click();
  await expect(list).toBeHidden();
  await expect(field).toHaveValue("adjv3-software");
});

test("Disable propagate fault starts the backend with --disable-propagate-fault", async ({
  selector,
}) => {
  // The backend downloads the ADJ before it reports the flag.
  test.setTimeout(60_000);
  const { app, page } = selector;
  await page.locator("#disable-propagate-fault").check();
  await page.getByRole("button", { name: "Testing View", exact: true }).click();

  const logPage = await waitForWindow(app, "/log-viewer/index.html");
  await expect(logPage.locator("body")).toContainText(
    "--disable-propagate-fault",
    { timeout: 45_000 },
  );
});

test("About on the selector opens the About window", async ({ selector }) => {
  const { app, page } = selector;
  const opened = app.waitForEvent("window");
  await page.getByRole("button", { name: "About" }).click();
  const about = await opened;
  await expect(about).toHaveURL(/\/about\/index\.html$/);
  await expect(about.getByRole("heading", { level: 1 })).toHaveText(
    "Control Station",
  );
});

test("Settings on the selector saves the settings of the next view", async ({
  selector,
}) => {
  // The backend downloads the ADJ before it starts its clients.
  test.setTimeout(90_000);
  const { app, page } = selector;
  // Not in the temporary profile: a development build has its config.json here
  const original = await readFile(CONFIG_PATH, "utf8");
  const readBoards = async () =>
    JSON.parse(await readFile(CONFIG_PATH, "utf8")).tcp.boards;
  const openSettings = async () => {
    await page.getByRole("button", { name: "Settings" }).click();
    return waitForWindow(app, "/testing-view/settings.html");
  };
  try {
    const config = JSON.parse(original);
    config.tcp.boards = ["BCU", "LCU"];
    await writeFile(CONFIG_PATH, JSON.stringify(config));

    const settings = await openSettings();
    const board = settings.getByRole("checkbox", { name: "LCU", exact: true });
    await expect(board).toBeChecked();
    await board.click();
    // No backend lists the boards here, but it can still be checked again
    await expect(board).not.toBeChecked();
    const closed = settings.waitForEvent("close");
    await settings.getByRole("button", { name: "Save Changes" }).click();
    await closed;
    expect(await readBoards()).toEqual(["BCU"]);

    // Nothing started: only the selector is open
    expect(app.windows()).toHaveLength(1);

    const reopened = await openSettings();
    await expect(
      reopened.getByRole("checkbox", { name: "BCU", exact: true }),
    ).toBeChecked();

    // The selector does nothing until they are closed
    const fault = page.locator("#disable-propagate-fault");
    const { x, y } = (await fault.boundingBox())!;
    await page.mouse.click(x + 8, y + 8);
    await expect(fault).not.toBeChecked();
    const closedAgain = reopened.waitForEvent("close");
    await reopened.getByRole("button", { name: "Cancel" }).click();
    await closedAgain;
    await page.mouse.click(x + 8, y + 8);
    await expect(fault).toBeChecked();

    // The backend starts with what was saved: a TCP client only for BCU
    await page
      .getByRole("button", { name: "Testing View", exact: true })
      .click();
    const logPage = await waitForWindow(app, "/log-viewer/index.html");
    await expect(logPage.locator("body")).toContainText(
      "starting TCP board clients boards=1",
      { timeout: 45_000 },
    );
  } finally {
    await writeFile(CONFIG_PATH, original);
  }
});
