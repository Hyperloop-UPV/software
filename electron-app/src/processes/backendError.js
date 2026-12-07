/**
 * @module processes
 * @description Crash-dialog text for the backend: strips ANSI codes, lays
 * out the backend's tracing lines, and maps known errors to advice.
 */

/**
 * Known errors of the backend, matched against its last error line, with
 * a short message and what to do. The first match wins, so the more
 * specific patterns go first.
 */
const ERROR_HINTS = [
  {
    pattern: /could not read the configuration file/,
    message: "Config file not found",
    advice:
      "The configuration file could not be read. Open it from Tools > Open config.json, or remove it so it is created again from the template.",
  },
  {
    pattern: /the configuration file .* is not valid/,
    message: "Config file has errors",
    advice:
      "config.json is not valid JSON or has a field the backend does not know (a typo, or a field that no longer exists). Fix it in the Settings menu or Tools > Open config.json.",
  },
  {
    pattern: /TCP board .* is not declared in the ADJ/,
    message: "Unknown TCP board",
    advice:
      "config.json names a board that this ADJ branch does not have. Pick another branch in the selector, or change the boards in Settings.",
  },
  {
    pattern: /could not get the ADJ/,
    message: "ADJ not available",
    advice:
      "The ADJ could not be downloaded. Check that the branch exists. If this is the first run, connect to the internet so the ADJ can be downloaded.",
  },
  {
    pattern: /could not load the ADJ|the ADJ's/,
    message: "ADJ has errors",
    advice:
      "The ADJ was downloaded but does not load. Check the ADJ of the selected branch, or pick another branch.",
  },
  {
    pattern: /Cannot assign requested address|os error 99\b|os error 10049\b/,
    message: "Network address unavailable",
    advice:
      "The backend IP address in the ADJ doesn't exist on this machine. Check your network adapter or the ADJ.",
  },
  {
    pattern: /Address already in use|os error 98\b|os error 10048\b/,
    message: "Port already in use",
    advice:
      "Another process, probably another backend, is using the same port. Close it and try again.",
  },
  {
    pattern: /lost connection to the last frontend/,
    message: "Frontend lost",
    advice:
      "No window sent its heartbeat within websocket.heartbeat_timeout_ms, so the backend stopped and sent the fault.",
  },
];

/**
 * Removes ANSI color codes.
 * @param {string} text
 * @returns {string}
 */
function stripAnsi(text) {
  return text.replace(/\x1b\[[0-9;]*m/g, "");
}

/**
 * Lays out one tracing line ("TIME LEVEL target: message key=value ...")
 * with its level, target, message and each field on its own line. Other
 * lines are returned as they are.
 * @param {string} line - A line without ANSI codes.
 * @returns {string}
 * @example
 * formatLine("2026-01-01T00:00:00Z ERROR station: stopping error=could not read the configuration file config.json");
 * // "[ERROR] station\n  stopping\n  error: could not read the configuration file config.json"
 */
function formatLine(line) {
  const m = line.match(
    /^\S+\s+(ERROR|WARN|INFO|DEBUG|TRACE)\s+([^\s:]+(?:::[^\s:]+)*):\s+(.*)$/,
  );
  if (!m) return line;
  const [, level, target, rest] = m;
  // A field starts at " key=", and its value runs until the next field.
  const body = rest.replace(/\s+(\w+)=/g, "\n  $1: ");
  return `[${level}] ${target}\n  ${body.trim()}`;
}

/**
 * Lays out every line of the backend's error output.
 * @param {string} text - Output without ANSI codes.
 * @returns {string}
 */
function formatBackendError(text) {
  return text.split("\n").filter(Boolean).map(formatLine).join("\n\n");
}

/**
 * The crash dialog's text: the known error's message and advice, if one
 * matches, followed by the formatted output.
 * @param {string} raw - Output without ANSI codes, used for matching.
 * @param {string} formatted - The same output, formatted for display.
 * @returns {string}
 */
function getHint(raw, formatted) {
  const match = ERROR_HINTS.find(({ pattern }) => pattern.test(raw));
  return match
    ? `${match.message}\n\n${match.advice}\n\n${formatted}`
    : formatted;
}

export { formatBackendError, formatLine, getHint, stripAnsi };
