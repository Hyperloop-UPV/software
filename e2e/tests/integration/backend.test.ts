import { expect, test } from "../../fixtures/electron";

/** The parts of the backend's config.json these tests read. */
type TestConfig = {
  tcp: { boards: string[] };
  http?: { address?: string };
};
type Bridge = {
  getConfig(): Promise<TestConfig>;
  getCurrentView(): Promise<string>;
  getAppVersion(): Promise<string>;
};

test("renderer IPC reads the current view, version and actual configuration", async ({
  page,
}) => {
  const result = await page.evaluate(async () => {
    const api = (window as unknown as { electronAPI: Bridge }).electronAPI;
    return {
      config: await api.getConfig(),
      view: await api.getCurrentView(),
      version: await api.getAppVersion(),
    };
  });
  expect(result.view).toBe("testing-view");
  expect(result.version).toMatch(/^\d+\.\d+\.\d+/);
  expect(result.config.tcp.boards.length).toBeGreaterThan(0);
});

test("the real backend serves telemetry and command catalogs to the renderer", async ({
  page,
}) => {
  const result = await page.evaluate(async () => {
    const config = await (
      window as unknown as { electronAPI: Bridge }
    ).electronAPI.getConfig();
    // The backend's default address, which the frontends expect.
    const base = `http://${config.http?.address ?? "127.0.0.1:4000"}/backend`;
    const endpoints = ["/adj/DataPackets", "/adj/OrderPackets"];
    const catalogs = await Promise.all(
      endpoints.map(async (endpoint) => {
        const response = await fetch(`${base}${endpoint}`);
        if (!response.ok)
          throw new Error(`Catalog ${endpoint}: HTTP ${response.status}`);
        return response.json() as Promise<{
          boards: { name: string; packets?: unknown[]; orders?: unknown[] }[];
        }>;
      }),
    );
    return {
      configured: config.tcp.boards,
      telemetry: catalogs[0].boards,
      commands: catalogs[1].boards,
    };
  });
  expect(result.telemetry.length).toBeGreaterThan(0);
  expect(result.commands.length).toBeGreaterThan(0);
  // Catalogs describe the full ADJ, not only the boards enabled in tcp.boards.
  for (const board of [...result.telemetry, ...result.commands]) {
    expect(typeof board.name).toBe("string");
    expect(board.name.length).toBeGreaterThan(0);
  }
  for (const configured of result.configured) {
    expect(result.telemetry.map((board) => board.name)).toContain(configured);
    expect(result.commands.map((board) => board.name)).toContain(configured);
  }
  expect(
    result.telemetry.some((board) => (board.packets?.length ?? 0) > 0),
  ).toBe(true);
  expect(result.commands.some((board) => (board.orders?.length ?? 0) > 0)).toBe(
    true,
  );
  await expect(page.getByTestId("mode-badge")).toHaveAttribute(
    "data-mode",
    "active",
  );
});

test("the renderer can subscribe to connection state over a real backend WebSocket", async ({
  page,
}) => {
  // Read-only subscription: no vehicle commands, network mocks or backend changes.
  const message = await page.evaluate(async () => {
    const config = await (
      window as unknown as { electronAPI: Bridge }
    ).electronAPI.getConfig();
    const address = config.http?.address ?? "127.0.0.1:4000";
    return new Promise<{
      topic: string;
      payload: Record<string, { name: string; isConnected: boolean }>;
    }>((resolve, reject) => {
      const socket = new WebSocket(`ws://${address}/backend/ws`);
      const timer = setTimeout(
        () => finish(new Error("Timed out waiting for connection state")),
        8000,
      );
      let finished = false;
      function finish(
        error?: Error,
        data?: {
          topic: string;
          payload: Record<string, { name: string; isConnected: boolean }>;
        },
      ) {
        if (finished) return;
        finished = true;
        clearTimeout(timer);
        socket.close();
        if (error) reject(error);
        else resolve(data!);
      }
      socket.onopen = () =>
        socket.send(
          JSON.stringify({
            topic: "connection/update",
            payload: { subscribe: true },
          }),
        );
      socket.onmessage = (event) => {
        try {
          finish(undefined, JSON.parse(event.data));
        } catch {
          finish(new Error("Invalid backend WebSocket JSON"));
        }
      };
      socket.onerror = () => finish(new Error("Backend WebSocket failed"));
      socket.onclose = () =>
        finish(new Error("Backend WebSocket closed before a response"));
    });
  });
  expect(message.topic).toBe("connection/update");
  expect(message.payload).not.toBeNull();
  expect(Array.isArray(message.payload)).toBe(false);
  for (const connection of Object.values(message.payload)) {
    expect(typeof connection.name).toBe("string");
    expect(typeof connection.isConnected).toBe("boolean");
  }
});
