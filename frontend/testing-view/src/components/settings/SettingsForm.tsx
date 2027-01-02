import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@hyperloopupv/frontend-kit";
import { ChevronDown } from "@hyperloopupv/frontend-kit/icons";
import { get } from "lodash";
import { useMemo, useState } from "react";
import { getSettingsSchema } from "../../constants/settingsSchema";
import {
  boardOptions,
  numberFieldError,
  withConfigValue,
} from "../../lib/settings";
import type { ConfigData, ConfigValue } from "../../types/common/config";
import type {
  SettingField,
  SettingsSection,
} from "../../types/common/settings";
import type { BoardName } from "../../types/data/board";
import { BooleanField } from "./BooleanField";
import { MultiCheckboxField } from "./MultiCheckboxField";
import { NumberField } from "./NumberField";
import { PathField } from "./PathField";
import { SelectField } from "./SelectField";
import { TextField } from "./TextField";

interface SettingsFormProps {
  config: ConfigData;
  /** The boards of the ADJ; empty while they are not known. */
  boards: readonly BoardName[];
  onChange: (newConfig: ConfigData) => void;
  /** Invalid fields, by path, with the reason. */
  errors: Record<string, string>;
  onErrorChange: (path: string, error: string | null) => void;
}

const getBoards = (config: ConfigData) =>
  (get(config, "tcp.boards") as BoardName[] | undefined) ?? [];

/** Fields that take the whole width of their section. */
const isWide = (field: SettingField) =>
  field.type === "multi-checkbox" || field.type === "path";

/**
 * The settings form: one accordion item per section of config.json, each
 * opening and closing on its own.
 */
export const SettingsForm = ({
  config,
  boards: adjBoards,
  onChange,
  errors,
  onErrorChange,
}: SettingsFormProps) => {
  const configuredBoards = getBoards(config);
  // The boards the form opened with: unchecking one that is not in the ADJ
  // (or any, when the ADJ is not known) must not take it off the list.
  const [initialBoards] = useState(configuredBoards);
  const boards = useMemo(
    () => boardOptions(adjBoards, initialBoards),
    [adjBoards, initialBoards],
  );
  const schema = useMemo(
    () => getSettingsSchema(boards.options),
    [boards.options],
  );

  const setValue = (path: string, value: ConfigValue | undefined) =>
    onChange(withConfigValue(config, path, value));

  const handleNumberChange = (field: SettingField, text: string) => {
    const error = numberFieldError(text, field);
    onErrorChange(field.path, error);
    if (error) return;
    setValue(field.path, text.trim() === "" ? undefined : Number(text.trim()));
  };

  const renderField = (field: SettingField) => {
    const currentValue = get(config, field.path) as ConfigValue | undefined;

    switch (field.type) {
      case "text":
        return (
          <TextField
            field={field}
            value={(currentValue as string | undefined) ?? ""}
            onChange={(value) => setValue(field.path, value)}
          />
        );

      case "number":
        return (
          <NumberField
            field={field}
            value={typeof currentValue === "number" ? currentValue : undefined}
            onChange={(text) => handleNumberChange(field, text)}
            error={errors[field.path] ?? null}
          />
        );

      case "boolean":
        return (
          <BooleanField
            field={field}
            value={
              (currentValue as boolean | undefined) ??
              (field.default as boolean | undefined) ??
              false
            }
            onChange={(value) => setValue(field.path, value)}
          />
        );

      case "multi-checkbox":
        return (
          <MultiCheckboxField
            field={field}
            value={(currentValue as string[] | undefined) ?? []}
            onChange={(value) => setValue(field.path, value)}
            unknown={boards.unknown}
          />
        );

      case "path":
        return (
          <PathField
            field={{
              ...field,
              placeholder: `${field.default ?? ""} (default)`,
            }}
            value={(currentValue as string | undefined) ?? ""}
            onChange={(value) => setValue(field.path, value)}
          />
        );

      case "select":
        return (
          <SelectField
            field={field}
            value={
              (currentValue as string | undefined) ??
              (field.default as string | undefined) ??
              ""
            }
            onChange={(value) => setValue(field.path, value)}
          />
        );

      default:
        return null;
    }
  };

  const sectionSummary = (section: SettingsSection) => {
    const invalid = section.fields.filter((field) => errors[field.path]).length;
    if (invalid > 0) {
      return (
        <span className="text-destructive text-xs font-normal">
          {invalid} invalid {invalid === 1 ? "field" : "fields"}
        </span>
      );
    }
    if (section.fields.some((field) => field.path === "tcp.boards")) {
      return (
        <span className="text-muted-foreground text-xs font-normal">
          {configuredBoards.length} of {boards.options.length} boards
        </span>
      );
    }
    return null;
  };

  return (
    <div className="space-y-3">
      {schema.map((section) => (
        <Collapsible
          key={section.title}
          defaultOpen={section.defaultOpen}
          className="bg-card overflow-hidden rounded-lg border"
        >
          <CollapsibleTrigger className="hover:bg-accent/30 group flex w-full items-center justify-between gap-4 px-4 py-3 text-left transition-colors">
            <div className="min-w-0">
              <div className="flex items-baseline gap-2">
                <h3 className="text-sm font-semibold">{section.title}</h3>
                {sectionSummary(section)}
              </div>
              {section.description && (
                <p className="text-muted-foreground mt-0.5 text-xs">
                  {section.description}
                </p>
              )}
            </div>
            <ChevronDown className="text-muted-foreground h-4 w-4 shrink-0 transition-transform duration-200 group-data-[state=open]:rotate-180" />
          </CollapsibleTrigger>
          <CollapsibleContent>
            <div className="grid gap-x-6 gap-y-5 border-t p-4 sm:grid-cols-2">
              {section.fields.map((field) => (
                <div
                  key={field.path}
                  className={isWide(field) ? "sm:col-span-2" : undefined}
                >
                  {renderField(field)}
                  {field.description && (
                    <p className="text-muted-foreground mt-1.5 text-xs">
                      {field.description}
                    </p>
                  )}
                </div>
              ))}
            </div>
          </CollapsibleContent>
        </Collapsible>
      ))}
    </div>
  );
};
