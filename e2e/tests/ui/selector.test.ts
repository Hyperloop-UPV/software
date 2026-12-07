import { expect, test, waitForWindow } from "../../fixtures/electron";

test("the selector starts at the default ADJ branch, with faults propagated", async ({
  selector,
}) => {
  const { page } = selector;
  await expect(page.locator("#adj-branch")).toHaveValue("adjv3-software");
  await expect(page.locator("#disable-propagate-fault")).not.toBeChecked();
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
