import {
  _electron as electron,
  expect,
  test as base,
  type ElectronApplication,
  type Page,
} from "@playwright/test";
import path from "path";
import os from "node:os";
import { access, mkdtemp, rm } from "node:fs/promises";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ELECTRON_APP_PATH = path.resolve(__dirname, "../../electron-app");

function findWindow(app: ElectronApplication, pathname: string) {
  return app.windows().find((page) => {
    return !page.isClosed() && new URL(page.url()).pathname.endsWith(pathname);
  });
}

async function waitForWindow(app: ElectronApplication, pathname: string) {
  // Windows can be created before they navigate, or before a fixture subscribes.
  await expect
    .poll(() => Boolean(findWindow(app, pathname)), { timeout: 15_000 })
    .toBe(true);
  return findWindow(app, pathname)!;
}

type ElectronFixtures = {
  app: ElectronApplication;
  page: Page;
  logPage: Page;
  /** The app at its mode selector, before any mode (or backend) starts. */
  selector: { app: ElectronApplication; page: Page };
  /** Opens the app in Testing View. Every call in a test uses the same profile. */
  launch: () => Promise<{ app: ElectronApplication; page: Page }>;
};

/** The config.json of the app in a test, which is in its profile. */
export const configPathOf = async (app: ElectronApplication) =>
  path.join(
    await app.evaluate(({ app }) => app.getPath("userData")),
    "config.json",
  );

/** Runs `body` with a fresh temporary profile, and removes it afterwards. */
async function withProfile(body: (profile: string) => Promise<void>) {
  const profile = await mkdtemp(path.join(os.tmpdir(), "control-station-e2e-"));
  try {
    await body(profile);
  } finally {
    await rm(profile, { recursive: true, force: true, maxRetries: 5 });
  }
}

async function launchApp(profile: string) {
  for (const mode of (process.env.E2E_REQUIRED_VIEWS ?? "testing").split(",")) {
    await access(
      path.join(
        ELECTRON_APP_PATH,
        "renderer",
        `${mode.trim()}-view`,
        "index.html",
      ),
    );
  }
  return electron.launch({
    args: ["--no-sandbox", path.join(__dirname, "electron-main.cjs")],
    cwd: ELECTRON_APP_PATH,
    env: {
      ...process.env,
      NODE_ENV: "test",
      CONTROL_STATION_E2E_PROFILE: profile,
      // A test that saves the settings must not change the developer's
      CONTROL_STATION_CONFIG: path.join(profile, "config.json"),
    },
  });
}

/**
 * Launches Electron with a fresh temporary profile, runs `body`, then closes
 * Electron and removes the profile, even if `body` fails.
 */
async function withApp(body: (app: ElectronApplication) => Promise<void>) {
  await withProfile(async (profile) => {
    const app = await launchApp(profile);
    try {
      await body(app);
    } finally {
      await app.close();
    }
  });
}

/** Goes from the mode selector to Testing View. */
async function enterTestingView(app: ElectronApplication) {
  // A build containing only Testing View selects it automatically. Otherwise
  // enter through the same mode selector button used during normal startup.
  await expect
    .poll(
      async () => {
        if (findWindow(app, "/testing-view/index.html")) return true;

        const selector = findWindow(app, "/mode-selector/index.html");
        if (!selector) return false;
        try {
          if ((await selector.locator("#button-grid button").count()) > 1) {
            await selector
              .getByRole("button", { name: "Testing View", exact: true })
              .click();
            return true;
          }
        } catch (error) {
          // Single-view builds close the selector automatically. It can
          // disappear during any awaited locator call, including click.
          // Retry discovery so the Testing View window confirms startup.
          if (!selector.isClosed()) throw error;
        }
        return false;
      },
      { timeout: 15_000 },
    )
    .toBe(true);

  await waitForWindow(app, "/testing-view/index.html");
  await waitForWindow(app, "/log-viewer/index.html");
}

/** The main Testing window, once the real backend is connected. */
async function waitForTestingPage(app: ElectronApplication) {
  const page = await waitForWindow(app, "/testing-view/index.html");
  await page.waitForLoadState("domcontentloaded");
  await expect(page.getByTestId("mode-badge")).toHaveAttribute(
    "data-mode",
    "active",
    { timeout: 15_000 },
  );
  return page;
}

export const test = base.extend<ElectronFixtures>({
  app: async ({}, use) => {
    await withApp(async (app) => {
      await enterTestingView(app);
      await use(app);
    });
  },

  selector: async ({}, use) => {
    await withApp(async (app) => {
      const page = await waitForWindow(app, "/mode-selector/index.html");
      await page.waitForLoadState("domcontentloaded");
      await use({ app, page });
    });
  },

  // Locate windows by their loaded view, independently of creation order.
  logPage: async ({ app }, use) => {
    const page = await waitForWindow(app, "/log-viewer/index.html");
    await page.waitForLoadState("domcontentloaded");
    await use(page);
  },

  // Interactive tests require the real backend, not a terminal error/mock state.
  page: async ({ app }, use) => {
    await use(await waitForTestingPage(app));
  },

  launch: async ({}, use) => {
    await withProfile(async (profile) => {
      const running = new Set<ElectronApplication>();
      try {
        await use(async () => {
          const app = await launchApp(profile);
          running.add(app);
          app.once("close", () => running.delete(app));
          await enterTestingView(app);
          return { app, page: await waitForTestingPage(app) };
        });
      } finally {
        for (const app of running) await app.close();
      }
    });
  },
});

export { expect } from "@playwright/test";
export { waitForWindow };
