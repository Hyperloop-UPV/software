import { expect, test, waitForWindow } from "../../fixtures/electron";

test("the selector starts at the default ADJ branch, with faults propagated", async ({
  selector,
}) => {
  const { page } = selector;
  await expect(page.locator("#adj-branch")).toHaveValue("adjv3-software");
  await expect(page.locator("#disable-propagate-fault")).not.toBeChecked();
});

test("the ADJ branch list opens in the window and picks a branch", async ({
  selector,
}) => {
  // A plain <select> opens an OS popup, which never showed in this frameless,
  // transparent window: base-select draws the list in the page.
  const { page } = selector;
  const select = page.locator("#adj-branch");
  const isOpen = () => select.evaluate((element) => element.matches(":open"));

  await select.click();
  await expect.poll(isOpen).toBe(true);
  // Online the list comes from GitHub; offline it still offers the default.
  const option = page.getByRole("option", {
    name: "adjv3-software",
    exact: true,
  });
  await expect(option).toBeVisible();
  await option.click();
  await expect.poll(isOpen).toBe(false);
  await expect(select).toHaveValue("adjv3-software");

  await select.click();
  await expect.poll(isOpen).toBe(true);
  await page.keyboard.press("Escape");
  await expect.poll(isOpen).toBe(false);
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
