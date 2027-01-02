import { EventEmitter } from "node:events";
import { expect, it, vi } from "vitest";
import { app } from "electron";
import { closeBeforeParent } from "../modalWindow.js";

vi.mock("electron", async () => {
  const { EventEmitter } = await import("node:events");
  return { app: new EventEmitter() };
});

function createWindow() {
  const window = new EventEmitter();
  let destroyed = false;
  window.isDestroyed = () => destroyed;
  window.destroy = vi.fn(() => {
    destroyed = true;
    window.emit("closed");
  });
  return window;
}

it.each([
  ["its parent closes", (parent) => parent.emit("close")],
  ["the app quits", () => app.emit("before-quit")],
])("closes when %s, and stops listening", (_, leave) => {
  const parent = createWindow();
  const window = createWindow();
  closeBeforeParent(window, parent);
  expect(window.destroy).not.toHaveBeenCalled();

  leave(parent);
  expect(window.destroy).toHaveBeenCalledOnce();
  expect(parent.listenerCount("close")).toBe(0);
  expect(app.listenerCount("before-quit")).toBe(0);
});

it("leaves a window without a parent alone", () => {
  const window = createWindow();
  closeBeforeParent(window, null);
  app.emit("before-quit");
  expect(window.destroy).not.toHaveBeenCalled();
});
