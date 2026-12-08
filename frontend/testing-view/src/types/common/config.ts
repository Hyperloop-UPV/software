/**
 * A value in the backend's config.json: a leaf (text, number, boolean,
 * list of board names) or a nested section (`event.queues`...).
 */
export type ConfigValue = string | number | boolean | string[] | ConfigData;

/**
 * The backend's config.json, as read from Electron (`getConfig`). Sections
 * nest (`event.queues.orders`) and some fields sit at the top level
 * (`sntp`, `shutdown_grace_ms`), so it is a recursive map. See
 * `backend/crates/station/src/config/README.md` for every field.
 */
export interface ConfigData {
  [key: string]: ConfigValue;
}
