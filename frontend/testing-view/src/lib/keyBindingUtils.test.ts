import { describe, expect, it } from "vitest";
import { canRunKeyBinding } from "./keyBindingUtils";

/** A key press on an element, with only what canRunKeyBinding reads. */
const press = (
  key: string,
  element: Record<string, unknown> = { tagName: "BODY" },
  modifiers: Partial<KeyboardEvent> = {},
) =>
  canRunKeyBinding({
    key,
    ctrlKey: false,
    altKey: false,
    metaKey: false,
    ...modifiers,
    target: { closest: () => null, ...element } as unknown as EventTarget,
  });

const input = (type: string) => ({ tagName: "INPUT", type });

describe("canRunKeyBinding", () => {
  it("runs bindings when nothing is being typed", () => {
    expect(press("o")).toBe(true);
    expect(press("o", { tagName: "BUTTON" })).toBe(true);
    expect(press("o", input("checkbox"))).toBe(true);
  });

  it("runs bindings when the target is not an element", () => {
    expect(press("o", { closest: undefined, tagName: undefined })).toBe(true);
  });

  it.each([
    ["text input", input("text")],
    ["textarea", { tagName: "TEXTAREA" }],
    ["editable element", { tagName: "DIV", isContentEditable: true }],
    ["open list or menu", { tagName: "DIV", closest: () => ({}) }],
  ])("leaves every key to a focused %s", (_name, element) => {
    for (const key of ["o", "O", " ", "Enter", "ArrowDown"])
      expect(press(key, element)).toBe(false);
  });

  it("keeps bindings working from a number input", () => {
    for (const key of ["o", " ", "Enter", "Escape"])
      expect(press(key, input("number"))).toBe(true);
  });

  it("leaves the keys that edit a number to its input", () => {
    for (const key of ["7", "-", ".", ",", "e", "E", "ArrowUp", "Delete"])
      expect(press(key, input("number"))).toBe(false);
  });

  it.each(["ctrlKey", "altKey", "metaKey"])(
    "leaves shortcuts with %s alone",
    (modifier) => {
      expect(press("o", undefined, { [modifier]: true })).toBe(false);
    },
  );
});
