// Decides when a key press belongs to what the user is doing (typing, picking
// from a list, a system shortcut) and must not run a key binding. It doesn't
// know about bindings or orders: useGlobalKeyBindings runs those.

/** Inputs where a letter has no effect, so nothing is being typed. */
const NON_TEXT_INPUTS = ["checkbox", "radio", "button"];

/** Inputs that only take a number: most keys do nothing there. */
const NUMBER_INPUTS = ["number", "range"];

/** Keys that edit or move through a number. */
const NUMBER_EDITING_KEY =
  /^([\d+\-.,e]|Arrow(Up|Down|Left|Right)|Home|End|Delete|Backspace)$/i;

/** Keys that open a closed list, or pick the option that starts with them. */
const LIST_KEY = /^(.|Enter|Arrow(Up|Down))$/u;

/** Whether a number parameter takes this key while it has the focus. */
export const isNumberEditingKey = (key: string) => NUMBER_EDITING_KEY.test(key);

/** Whether the focused element uses this key itself. */
const isUsedByTarget = (key: string, target: EventTarget | null): boolean => {
  const element = target as Partial<HTMLInputElement> | null;

  const isInside = (selector: string) => Boolean(element?.closest?.(selector));

  // Open lists and menus jump to the option that starts with the typed letter.
  // Some dialogs take every key.
  if (isInside('[role="listbox"], [role="menu"], [data-key-bindings="off"]'))
    return true;
  if (element?.isContentEditable || element?.tagName === "TEXTAREA")
    return true;
  if (element?.tagName !== "INPUT")
    return isInside('[role="combobox"]') && LIST_KEY.test(key);

  const type = element.type ?? "text";
  // The focus stays in an order's parameter after typing it, and its bindings
  // must still work from there
  if (NUMBER_INPUTS.includes(type)) return isNumberEditingKey(key);
  return !NON_TEXT_INPUTS.includes(type);
};

/** Whether a key press may run a key binding. */
export function canRunKeyBinding(
  event: Pick<
    KeyboardEvent,
    "key" | "ctrlKey" | "altKey" | "metaKey" | "target"
  >,
): boolean {
  if (event.ctrlKey || event.altKey || event.metaKey) return false;
  return !isUsedByTarget(event.key, event.target);
}
