import type { CommandParameter } from "../types/data/commandCatalogItem";

/** Kind of a param: a number, one of the enum options or a boolean. */
export const getParameterKind = ({ type }: CommandParameter) =>
  typeof type === "object"
    ? "enum"
    : type === "boolean"
      ? "boolean"
      : "numeric";

/** Type of a param as `order/send` expects it: its wire type (like "float32"), "bool" or "enum". */
export const getFieldType = ({ type }: CommandParameter) =>
  typeof type === "object" ? "enum" : type === "boolean" ? "bool" : type;

/** Options of an enum param (empty for the rest). */
export const getEnumOptions = ({ type }: CommandParameter) =>
  typeof type === "object" ? type.options : [];

export const getDefaultParameterValues = (
  fields: CommandParameter[],
): Record<string, any> => {
  const defaults: Record<string, any> = {};

  fields.forEach((field) => {
    const kind = getParameterKind(field);
    if (kind === "numeric") {
      defaults[field.alias] = "";
    } else if (kind === "enum") {
      defaults[field.alias] = getEnumOptions(field)[0] || "";
    } else if (kind === "boolean") {
      defaults[field.alias] = false;
    }
  });

  return defaults;
};
