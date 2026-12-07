// Which backend logger wrote a session. The Rust backend marks its sessions
// with `"logger_version": "2"` in logger_settings.json; the Go backend wrote no
// version, so anything else, a missing settings file included, is version 1.
//
// This only names the version: what changes between the two formats is
// handled by the readers of each file.
import type { LoggerSettings, LoggerVersion } from "../../types/session";

/** The version a session's settings declare; 1 when they declare none. */
export function loggerVersion(settings: LoggerSettings | null): LoggerVersion {
  // String() also accepts a bare number 2, in case the backend writes one.
  return String(settings?.logger_version) === "2" ? 2 : 1;
}
