// Remembers the active workspace of this window in its URL. localStorage can't
// do it, because every Testing window shares it, and Electron reads the URL to
// open each window again with its workspace after saving the settings.

const PARAM = "workspace";

/** The id of the workspace this window was opened with, if any. */
export const getWindowWorkspace = () =>
  new URLSearchParams(window.location.search).get(PARAM);

/** Changes the workspace this window opens with. */
export function setWindowWorkspace(id: string | undefined) {
  const url = new URL(window.location.href);
  if (id) url.searchParams.set(PARAM, id);
  else url.searchParams.delete(PARAM);
  // The router keeps its own data in the state
  window.history.replaceState(window.history.state, "", url);
}
