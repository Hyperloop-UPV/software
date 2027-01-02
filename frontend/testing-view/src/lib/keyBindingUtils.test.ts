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

/** An element that is, or is inside, one that matches `selector`. */
const inside = (selector: string, tagName = "BUTTON") => ({
  tagName,
  closest: (selectors: string) => (selectors.includes(selector) ? {} : null),
});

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
    ["open list", inside('[role="listbox"]', "DIV")],
    ["open menu", inside('[role="menu"]', "DIV")],
    ["closed list", inside('[role="combobox"]')],
    ["dialog that takes them", inside('[data-key-bindings="off"]')],
  ])("leaves every key to a focused %s", (_name, element) => {
    for (const key of ["o", "O", " ", "Enter", "ArrowDown"])
      expect(press(key, element)).toBe(false);
  });

  it("runs from a closed list the keys that it doesn't use", () => {
    for (const key of ["Delete", "F5", "Escape"])
      expect(press(key, inside('[role="combobox"]'))).toBe(true);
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
