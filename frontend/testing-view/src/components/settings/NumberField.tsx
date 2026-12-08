import { Input } from "@hyperloopupv/frontend-kit/components/shadcn/input";
import { Label } from "@hyperloopupv/frontend-kit/components/shadcn/label";
import { useState } from "react";
import type { SettingField } from "../../types/common/settings";

interface NumberFieldProps {
  field: SettingField;
  /** The value in config.json, or undefined when it is left out. */
  value: number | undefined;
  /** The text as typed; the form checks it and updates the config. */
  onChange: (text: string) => void;
  /** Why the text is not valid, if it is not. */
  error: string | null;
}

/**
 * Number field of the settings form. It keeps the text as typed, so an
 * invalid value stays visible with its error instead of turning into 0 or
 * NaN. Empty means "the backend's default", shown as the placeholder.
 */
export const NumberField = ({
  field,
  value,
  onChange,
  error,
}: NumberFieldProps) => {
  const [text, setText] = useState(value === undefined ? "" : String(value));
  const id = `setting-${field.path}`;

  return (
    <div className="space-y-2">
      <Label htmlFor={id}>{field.label}</Label>
      <Input
        id={id}
        type="text"
        inputMode="numeric"
        value={text}
        placeholder={
          field.default === undefined ? undefined : `${field.default} (default)`
        }
        aria-invalid={error ? true : undefined}
        onChange={(e) => {
          setText(e.target.value);
          onChange(e.target.value);
        }}
      />
      {error && <p className="text-destructive text-xs">{error}</p>}
    </div>
  );
};
