/**
 * Type of the field component showed in the settings form and defined in the settings schema (configuration).
 */
export type FieldType =
  | "text"
  | "number"
  | "boolean"
  | "select"
  | "multi-checkbox"
  | "path";

/**
 * Generic props for a field component showed in the settings form.\
 * @template T - The type of the field value.
 * **!IMPORTANT:** it is a type used for input component and possibly doesn't match the actual type of the field value.\
 * **E.g.** number field value T should be a string, but the actual type is number.
 */
export interface FieldProps<T> {
  /** Field configuration */
  field: SettingField;
  /** Current value of the field */
  value: T;
  /** Function to handle the change of the field value */
  onChange: (value: T) => void;
  /** Loading state */
  loading?: boolean;
}

/**
 * One field of the settings form: one field of the backend's config.json.
 */
export type SettingField = {
  /** Label of the field. The text showed above the field itself. */
  label: string;

  /** Type of the field. It affects what kind of component is showed in the interface.\
   * **E.g.** checkboxes or multiple choice section. */
  type: FieldType;

  /** Options of the field */
  options?: string[];

  /** Placeholder of the field. The text showed inside the field when it is empty. */
  placeholder?: string;

  /** What the field does, shown under it. */
  description?: string;

  /** The value the backend uses when the field is not in config.json.\
   * A number field shows it as its placeholder, and clearing the field
   * removes it from the file, so the backend uses this value. */
  default?: number | string | boolean;

  /** Smallest value a number field accepts (0 when omitted). */
  min?: number;

  /** Path to the field in config.json.\
   * **E.g.** `tcp.boards` or `event.queues.orders`. */
  path: string;
};

/**
 * One section of the settings form, shown as an accordion item.
 */
export type SettingsSection = {
  /** Title of the section */
  title: string;

  /** What the section configures, shown under its title. */
  description?: string;

  /** Whether the section starts open. */
  defaultOpen?: boolean;

  /** Fields of the section */
  fields: SettingField[];
};
