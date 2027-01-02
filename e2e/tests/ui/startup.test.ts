import { expect, test, waitForWindow } from "../../fixtures/electron";

test("backend logs window opens with correct title", async ({ logPage }) => {
  await expect(logPage).toHaveTitle("Backend Logs");
});

test("control station window opens with correct title", async ({ page }) => {
  await expect(page).toHaveTitle("Hyperloop Testing View");
});

test("selecting Testing View closes the selector and opens its windows", async ({
  app,
  page,
  logPage,
}) => {
  await expect(page).toHaveURL(/\/testing-view\/index\.html(\?|$)/);
  await expect(logPage).toHaveURL(/\/log-viewer\/index\.html$/);
  await expect
    .poll(() =>
      app
        .windows()
        .some((window) => window.url().includes("/mode-selector/index.html")),
    )
    .toBe(false);
});

test("the windows need no internet to show", async ({ selector }) => {
  const { app, page } = selector;
  /** What the page loaded from outside the app, and its fonts. */
  const loaded = () => ({
    outside: performance
      .getEntriesByType("resource")
      .map((entry) => entry.name)
      .filter((url) => /^https?:/.test(url) && !url.includes("//127.0.0.1")),
    fonts: [...document.fonts]
      .filter((font) => font.status === "loaded")
      .map((font) => font.family.replaceAll('"', "")),
  });
  await expect
    .poll(() => page.evaluate(loaded))
    .toEqual({ outside: [], fonts: ["Roboto"] });

  await page.getByRole("button", { name: "Settings" }).click();
  const settings = await waitForWindow(app, "/testing-view/settings.html");
  await expect
    .poll(() => settings.evaluate(loaded))
    .toEqual({ outside: [], fonts: ["Archivo"] });
});
