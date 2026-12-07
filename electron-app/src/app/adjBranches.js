/**
 * @module app/adjBranches
 * @description The branches of the ADJ repository, for the mode selector's
 * branch list. The backend downloads the branch picked there.
 */

/** GitHub's list of the ADJ's branches, 100 per page (the most it allows). */
const ADJ_BRANCHES_URL =
  "https://api.github.com/repos/Hyperloop-UPV/adj/branches?per_page=100";

/** How long the whole listing may take before the selector gives up on it. */
const TIMEOUT_MS = 5000;

/** Pages followed at most, so a misbehaving `Link` header cannot loop. */
const MAX_PAGES = 10;

/**
 * The URL of the next page in a GitHub `Link` header, if there is one.
 * @param {string | null} header
 * @returns {string | null}
 */
function nextPage(header) {
  return header?.match(/<([^>]+)>;\s*rel="next"/)?.[1] ?? null;
}

/**
 * Lists the ADJ's branches, sorted.
 * @param {{fetchImpl?: typeof fetch, timeoutMs?: number}} [options]
 * @returns {Promise<string[]>}
 * @throws {Error} Without network, on a timeout, or if GitHub refuses.
 */
async function fetchAdjBranches({
  fetchImpl = fetch,
  timeoutMs = TIMEOUT_MS,
} = {}) {
  const signal = AbortSignal.timeout(timeoutMs);
  const names = new Set();
  let url = ADJ_BRANCHES_URL;

  for (let page = 0; url && page < MAX_PAGES; page++) {
    const response = await fetchImpl(url, {
      signal,
      headers: { Accept: "application/vnd.github+json" },
    });
    if (!response.ok) {
      throw new Error(`GitHub answered ${response.status}`);
    }
    const branches = await response.json();
    if (!Array.isArray(branches)) {
      throw new Error("GitHub did not answer with a list of branches");
    }
    for (const branch of branches) {
      if (typeof branch?.name === "string") names.add(branch.name);
    }
    url = nextPage(response.headers.get("link"));
  }

  return [...names].sort((a, b) => a.localeCompare(b));
}

/**
 * {@link fetchAdjBranches} for the IPC handler: never throws.
 * @param {Parameters<typeof fetchAdjBranches>[0]} [options]
 * @returns {Promise<{branches: string[], error: string | null}>} `error`
 *   says why the list is empty.
 */
async function getAdjBranches(options) {
  try {
    return { branches: await fetchAdjBranches(options), error: null };
  } catch (error) {
    return { branches: [], error: error.message };
  }
}

export { ADJ_BRANCHES_URL, fetchAdjBranches, getAdjBranches, nextPage };
