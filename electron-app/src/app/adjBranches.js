/**
 * @module app/adjBranches
 * @description The branches of the ADJ repository, for the mode selector's
 * branch list. The backend downloads the branch picked there.
 *
 * They are read the way `git ls-remote` reads them, from the repository's
 * git endpoint, which is also how the backend downloads the ADJ. GitHub's
 * REST API would need no parsing, but it allows 60 anonymous requests an
 * hour per public IP, which a shared network (a university's) uses up.
 */

/** The ref advertisement of the ADJ repository (git's smart HTTP protocol). */
const ADJ_REFS_URL =
  "https://github.com/Hyperloop-UPV/adj.git/info/refs?service=git-upload-pack";

/** How long the listing may take before the selector gives up on it. */
const TIMEOUT_MS = 5000;

/** The first line of every answer from `info/refs?service=git-upload-pack`. */
const SERVICE_LINE = "# service=git-upload-pack";

const BRANCH_PREFIX = "refs/heads/";

/**
 * The branch names in a git ref advertisement: pkt-lines, each a 4-digit
 * hex length (its own 4 bytes included) and `<sha> <ref>`, the first ref
 * followed by `\0<capabilities>`; `0000` separates the sections.
 * @param {Uint8Array} bytes
 * @returns {string[]} Sorted.
 * @throws {Error} If `bytes` is not a ref advertisement.
 */
function parseBranches(bytes) {
  const decoder = new TextDecoder();
  const lines = [];
  for (let offset = 0; offset < bytes.length; ) {
    const length = Number.parseInt(
      decoder.decode(bytes.subarray(offset, offset + 4)),
      16,
    );
    if (Number.isNaN(length) || (length > 0 && length < 4)) {
      throw new Error("GitHub did not answer with the ADJ's refs");
    }
    if (length > 0) {
      lines.push(decoder.decode(bytes.subarray(offset + 4, offset + length)));
    }
    offset += length || 4;
  }
  if (lines[0]?.trimEnd() !== SERVICE_LINE) {
    throw new Error("GitHub did not answer with the ADJ's refs");
  }

  const names = new Set();
  for (const line of lines.slice(1)) {
    const ref = line.split("\0")[0].trimEnd().split(" ")[1];
    if (ref?.startsWith(BRANCH_PREFIX)) {
      names.add(ref.slice(BRANCH_PREFIX.length));
    }
  }
  return [...names].sort((a, b) => a.localeCompare(b));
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
  const response = await fetchImpl(ADJ_REFS_URL, {
    signal: AbortSignal.timeout(timeoutMs),
  });
  if (!response.ok) {
    throw new Error(`GitHub answered ${response.status}`);
  }
  return parseBranches(new Uint8Array(await response.arrayBuffer()));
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

export { ADJ_REFS_URL, fetchAdjBranches, getAdjBranches, parseBranches };
