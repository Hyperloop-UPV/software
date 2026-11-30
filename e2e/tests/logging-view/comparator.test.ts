import { expect, test } from "@playwright/test";
import { openBoard, openSession, sidebar } from "./helpers";

test("comparator is a third mode that asks for the two sessions", async ({
  page,
}) => {
  await page.goto("/#/normal");
  await expect(
    page.getByRole("button", { name: /^(Comparator|Normal|Simple)$/ }),
  ).toHaveText(["Comparator", "Normal", "Simple"]);
  await page.getByRole("button", { name: "Comparator", exact: true }).click();
  await expect(page).toHaveURL(/#\/comparator$/);
  await expect(
    page.getByRole("heading", { name: "Open a logging session" }),
  ).toBeVisible();

  await openSession(page);
  await expect(
    page.getByRole("heading", { name: "Open a session to compare" }),
  ).toBeVisible();
  await expect(page.getByText("Session A is demo.")).toBeVisible();

  // The sidebar only picks what to compare here: no plot actions.
  await openBoard(page);
  await sidebar(page).getByText("velocity", { exact: true }).click();
  await expect(page.getByText("1 measurement selected")).toHaveCount(0);
  await sidebar(page)
    .getByText("velocity", { exact: true })
    .click({ button: "right" });
  await expect(page.getByRole("menuitem", { name: "New Plot" })).toHaveCount(0);
  await expect(
    page.getByRole("menuitemcheckbox", { name: "Selected" }),
  ).toBeVisible();
});
