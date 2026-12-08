/**
 * @module processes
 * @description What the backend is launched with besides its config file:
 * the options picked in the mode selector, checked and turned into flags.
 */

/** ADJ branch the backend downloads when none is picked (station's own default). */
const DEFAULT_ADJ_BRANCH = "adjv3-software";

/** The options used when nothing was picked: the default branch, faults propagated. */
const DEFAULT_LAUNCH_OPTIONS = Object.freeze({
  adjBranch: DEFAULT_ADJ_BRANCH,
  disablePropagateFault: false,
});

/**
 * A branch name the backend can take as the value of `--adj-branch`: the
 * characters of a git branch name, and no leading `-`, which would read as
 * another flag.
 */
const BRANCH_NAME = /^[A-Za-z0-9._][A-Za-z0-9._/-]*$/;

/**
 * Checks the options sent by the mode selector. Anything missing or not
 * valid falls back to the default, so a renderer can never pass an
 * arbitrary flag to the backend.
 * @param {unknown} raw - `{ adjBranch?: string, disablePropagateFault?: boolean }`.
 * @returns {{adjBranch: string, disablePropagateFault: boolean}}
 */
function normalizeLaunchOptions(raw) {
  const options = typeof raw === "object" && raw !== null ? raw : {};
  const adjBranch =
    typeof options.adjBranch === "string" && BRANCH_NAME.test(options.adjBranch)
      ? options.adjBranch
      : DEFAULT_ADJ_BRANCH;
  return {
    adjBranch,
    disablePropagateFault: options.disablePropagateFault === true,
  };
}

/**
 * The backend's command-line arguments.
 * @param {string} configPath - The config.json to load.
 * @param {{adjBranch: string, disablePropagateFault: boolean}} options
 * @returns {string[]}
 * @example
 * backendArgs("/cfg/config.json", { adjBranch: "main", disablePropagateFault: true });
 * // ["--config", "/cfg/config.json", "--adj-branch", "main", "--disable-propagate-fault"]
 */
function backendArgs(configPath, { adjBranch, disablePropagateFault }) {
  const args = ["--config", configPath, "--adj-branch", adjBranch];
  if (disablePropagateFault) args.push("--disable-propagate-fault");
  return args;
}

export {
  DEFAULT_ADJ_BRANCH,
  DEFAULT_LAUNCH_OPTIONS,
  backendArgs,
  normalizeLaunchOptions,
};
