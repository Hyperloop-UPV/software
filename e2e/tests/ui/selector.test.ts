import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { expect, test, waitForWindow } from "../../fixtures/electron";

const CONFIG_PATH = fileURLToPath(
  new URL("../../../electron-app/config.json", import.meta.url),
);

test("the selector starts at the default ADJ branch, with faults propagated", async ({
  selector,
}) => {
  const { app, page } = selector;
  const title = await app.evaluate(({ BrowserWindow }) =>
    BrowserWindow.getAllWindows()[0].getTitle(),
  );
  expect(title).toBe("Hyperloop UPV Control Station");
  await expect(page.locator("#adj-branch")).toHaveValue("adjv3-software");
  await expect(page.locator("#disable-propagate-fault")).not.toBeChecked();
});

test("the selector's window is as big as its card, and centred", async ({
  selector,
}) => {
  const { app, page } = selector;
  const card = page.locator(".card");
  const fits = async () => {
    const { width, height } = (await card.boundingBox())!;
    const size = await app.evaluate(({ BrowserWindow }) =>
      BrowserWindow.getAllWindows()[0].getContentSize(),
    );
    return (
      size[0] === Math.ceil(width) &&
      size[1] === Math.ceil(height) &&
      height > 400
    );
  };
  await expect.poll(fits).toBe(true);

  // Wayland does not tell an application where its windows are
  if (process.platform === "win32") {
    const offCentre = await app.evaluate(({ BrowserWindow, screen }) => {
      const window = BrowserWindow.getAllWindows()[0].getBounds();
      const { workArea } = screen.getDisplayMatching(window);
      return Math.max(
        Math.abs(window.x * 2 + window.width - workArea.x * 2 - workArea.width),
        Math.abs(
          window.y * 2 + window.height - workArea.y * 2 - workArea.height,
        ),
      );
    });
    expect(offCentre).toBeLessThanOrEqual(4);
  }

  // It grows with the card
  const before = (await card.boundingBox())!.height;
  await page.locator("#kernel-status").evaluate((status) => {
    status.textContent = "A message that takes a line of its own. ".repeat(4);
  });
  await expect
    .poll(async () => (await card.boundingBox())!.height)
    .toBeGreaterThan(before);
  await expect.poll(fits).toBe(true);
});

test("the empty parts of the selector's card move the window", async ({
  selector,
}) => {
  const { page } = selector;
  const region = (element: Element) =>
    getComputedStyle(element).getPropertyValue("-webkit-app-region");
  const card = page.locator(".card");
  await expect(
    page.getByRole("button", { name: "Testing View", exact: true }),
  ).toBeVisible();
  expect(await card.evaluate(region)).toBe("drag");

  // A control in a draggable area cannot be clicked
  const controls = card.locator("button, input, label");
  expect(await controls.count()).toBeGreaterThan(5);
  for (const control of await controls.all())
    expect(await control.evaluate(region)).toBe("no-drag");

  // A click outside the list closes it
  await page.locator("#adj-branch").click();
  await expect.poll(() => card.evaluate(region)).toBe("no-drag");
  await page.locator("h1").click();
  await expect.poll(() => card.evaluate(region)).toBe("drag");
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
