import { expect, test, waitForWindow } from "../../fixtures/electron";

test("the selector starts at the default ADJ branch, with faults propagated", async ({
  selector,
}) => {
  const { page } = selector;
  await expect(page.locator("#adj-branch")).toHaveAttribute(
    "data-value",
    "adjv3-software",
  );
  await expect(page.locator("#disable-propagate-fault")).not.toBeChecked();
});

test("the ADJ branch list opens in the window and picks a branch", async ({
  selector,
}) => {
  // A native <select> popup never showed in this frameless, transparent window.
  const { page } = selector;
  const trigger = page.locator("#adj-branch");
  const list = page.getByRole("listbox", { name: "ADJ branches" });
  const filter = page.getByRole("combobox", { name: "Filter ADJ branches" });

  await trigger.click();
  await expect(list).toBeVisible();
  await expect(filter).toBeFocused();
  // Online the list comes from GitHub; offline it still offers the default.
  const option = list
    .getByRole("option")
    .filter({ hasText: "adjv3-software" })
    .first();
  await expect(option).toHaveAttribute("aria-selected", "true");
  await option.click();
  await expect(list).toBeHidden();
  await expect(trigger).toHaveAttribute("data-value", "adjv3-software");

  // Keyboard: open, filter, Enter picks the first match, Escape just closes.
  await trigger.focus();
  await page.keyboard.press("ArrowDown");
  await expect(filter).toBeFocused();
  await filter.fill("adjv3");
  const first = await list
    .getByRole("option")
    .first()
    .locator(".name")
    .textContent();
  await page.keyboard.press("Enter");
  await expect(list).toBeHidden();
  await expect(trigger).toHaveAttribute("data-value", first!);
  await expect(trigger).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(list).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(list).toBeHidden();
  await expect(trigger).toHaveAttribute("data-value", first!);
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
