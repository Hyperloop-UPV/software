import { expect, type Page } from "@playwright/test";

// velocity = 0, 2, 1 · position = 1, 3, 2 · temperature = 2, 4, 3, sampled at
// 0, 50 and 100 s.
export const SIGNALS = ["velocity", "position", "temperature"];

/**
 * `orders`, when given, is the session's order/order.csv, times in ms.
 * `settings`, when given, is its logger_settings.json; call mockAdj first, or
 * opening the session fetches the real ADJ archive.
 */
export async function openSession(
  page: Page,
  folder = "demo",
  orders?: string,
  settings?: Record<string, unknown>,
) {
  await page.evaluate(
    async ({ names, folder, orders, settings }) => {
      const modulePath = "/src/store/store.ts";
      const { useStore } = await import(/* @vite-ignore */ modulePath);
      const files = names.map((name, index) => ({
        name: `${name}.csv`,
        webkitRelativePath: `${folder}/data/LCU/${name}.csv`,
        text: async () =>
          `0,LCU,backend,${index}\n50000,LCU,backend,${index + 2}\n100000,LCU,backend,${index + 1}`,
      }));
      if (orders)
        files.push({
          name: "order.csv",
          webkitRelativePath: `${folder}/order/order.csv`,
          text: async () => orders,
        });
      if (settings)
        files.push({
          name: "logger_settings.json",
          webkitRelativePath: `${folder}/logger_settings.json`,
          text: async () => JSON.stringify(settings),
        });
      await useStore.getState().openSession(files);
    },
    { names: SIGNALS, folder, orders, settings },
  );
}

/** logger_settings.json of a session written by the Rust backend. */
export const V2_SETTINGS = {
  adj_commit_hash: "0123456789abcdef",
  time_unit: "ms",
  date: "2026-11-27T15-31-05",
  logger_version: "2",
};

/** Serves `adj` as every ADJ archive snapshot; none (a 404) without one. */
export async function mockAdj(page: Page, adj?: object) {
  await page.route("**/ADJ-Archive/storage/*.json", (route) =>
    adj
      ? route.fulfill({ json: adj })
      : route.fulfill({ status: 404, body: "" }),
  );
}

// Session B for Comparator: the same measurements one unit higher, so A − B is
// −1 at every instant.
export async function openComparedSession(
  page: Page,
  folder = "other",
  names = SIGNALS,
  orders?: string,
) {
  await page.evaluate(
    async ({ names, folder, orders }) => {
      const modulePath = "/src/store/store.ts";
      const { useStore } = await import(/* @vite-ignore */ modulePath);
      const files = names.map((name, index) => ({
        name: `${name}.csv`,
        webkitRelativePath: `${folder}/data/LCU/${name}.csv`,
        text: async () =>
          `0,LCU,backend,${index + 1}\n50000,LCU,backend,${index + 3}\n100000,LCU,backend,${index + 2}`,
      }));
      if (orders)
        files.push({
          name: "order.csv",
          webkitRelativePath: `${folder}/order/order.csv`,
          text: async () => orders,
        });
      await useStore.getState().openComparedSession(files);
    },
    { names, folder, orders },
  );
}

export async function gotoNormal(page: Page) {
  await page.goto("/#/normal");
  await expect(
    page.getByRole("heading", { name: "Open a logging session" }),
  ).toBeVisible();
}

export const pane = (page: Page, number = 1) =>
  page.getByRole("region", { name: `Chart panel ${number}`, exact: true });

export const panes = (page: Page) =>
  page.getByRole("region", { name: /^Chart panel / });

export const paneMenu = (page: Page, number = 1) =>
  page.getByRole("menu", { name: `Chart ${number} actions` });

export const sidebar = (page: Page) =>
  page.locator('[data-slot="sidebar-content"]');

export async function openBoard(page: Page) {
  const board = sidebar(page).getByRole("button", { name: /^LCU/ });
  if ((await board.getAttribute("data-state")) !== "open") await board.click();
}

export async function plotSignals(page: Page, names: string[], number = 1) {
  await openBoard(page);
  for (const name of names)
    await sidebar(page).getByText(name, { exact: true }).click();
  await pane(page, number).click({ button: "right" });
  await paneMenu(page, number)
    .getByRole("menuitem", { name: /^Add \d+ selected measurements?$/ })
    .click();
  // Leave nothing selected, so the next call starts clean.
  for (const name of names)
    await sidebar(page).getByText(name, { exact: true }).click();
}

export async function pickPaneItem(
  page: Page,
  submenu: string,
  item: string,
  number = 1,
) {
  await pane(page, number).click({ button: "right" });
  await paneMenu(page, number)
    .getByRole("menuitem", { name: submenu, exact: true })
    .click();
  await page.getByRole("menuitem", { name: item, exact: true }).click();
}

/** The active dashboard's settings, straight from the store. */
export async function settings(page: Page) {
  return page.evaluate(async () => {
    const modulePath = "/src/store/store.ts";
    const { useStore } = await import(/* @vite-ignore */ modulePath);
    const state = useStore.getState();
    return state.normalDashboards.find(
      (dashboard: { id: string }) =>
        dashboard.id === state.activeNormalDashboardId,
    ).settings;
  });
}

/** Runs `body` as `(current) => next` over the active dashboard's settings. */
export async function patchSettings(page: Page, body: string) {
  await page.evaluate(async (source) => {
    const modulePath = "/src/store/store.ts";
    const { useStore } = await import(/* @vite-ignore */ modulePath);
    const state = useStore.getState();
    const change = new Function("current", source) as (
      current: object,
    ) => object;
    state.updateNormalDashboardSettings(state.activeNormalDashboardId, change);
  }, body);
}

/** The app's own ECharts instance for the `index`th chart matching `label`. */
export async function chartOption(
  page: Page,
  label = "Interactive signal chart",
  index = 0,
) {
  return page.evaluate(
    async ({ ariaLabel, index }) => {
      const modulePath = performance
        .getEntriesByType("resource")
        .find((entry) => /\/deps\/echarts\.js/.test(entry.name))!.name;
      const echarts = await import(/* @vite-ignore */ modulePath);
      const element = document.querySelectorAll(`[aria-label="${ariaLabel}"]`)[
        index
      ];
      const instance = echarts.getInstanceByDom(element);
      const xAxis = instance.getModel().getComponent("xAxis", 0).axis;
      const option = instance.getOption();
      const series = option.series as {
        name: string;
        data: unknown[];
        lineStyle?: { type?: string };
      }[];
      return {
        xType: xAxis.type as string,
        xExtent: xAxis.scale.getExtent() as [number, number],
        seriesLengths: series.map((item) => item.data.length),
        seriesNames: series.map((item) => item.name),
        lineTypes: series.map((item) => item.lineStyle?.type ?? "solid"),
        // y of each point of a line series.
        seriesValues: series.map((item) =>
          item.data.map((point) => (Array.isArray(point) ? point[1] : point)),
        ),
        yAxisCount: (option.yAxis as unknown[]).length,
      };
    },
    { ariaLabel: label, index },
  );
}

export async function readDownload(
  page: Page,
  trigger: () => Promise<void>,
): Promise<{ name: string; bytes: Buffer }> {
  const download = page.waitForEvent("download");
  await trigger();
  const file = await download;
  const stream = await file.createReadStream();
  const chunks: Buffer[] = [];
  for await (const chunk of stream) chunks.push(chunk as Buffer);
  return { name: file.suggestedFilename(), bytes: Buffer.concat(chunks) };
}
