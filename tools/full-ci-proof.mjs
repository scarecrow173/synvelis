// Synvelis Full CI evidence. The attempt reader follows Ruviform #1820;
// Synvelis requires all three Mac legs and its separate evidence job.
export const CHECKOUT_STEP = "Verify actual checkout SHA (v1)";
export const FULL_CI_JOBS = Object.freeze([
  "verify (ubuntu-latest)", "verify (windows-latest)", "verify-macos",
  "rt-verify",
  "gw10-verify (ubuntu-latest)", "gw10-verify (windows-latest)", "gw10-verify-macos",
  "msrv-verify",
  "ui-verify (ubuntu-latest)", "ui-verify (windows-latest)", "ui-verify-macos",
  "dep-guard", "evidence",
]);

const SHA_RE = /^[0-9a-f]{40}$/;
const PER_PAGE = 100;

function validId(id) {
  return Number.isSafeInteger(id) && id > 0;
}

function jobKey(job) {
  return job.run_attempt + ":" + job.name;
}

// Compare the same attempt via the attempt endpoint and the all-attempt
// list before accepting earlier, unaffected jobs of a partial rerun.
function sameJob(a, b) {
  const steps = (job) => job.steps.map((s) => [s?.name, s?.status, s?.conclusion, s?.number]);
  return a != null && a.id === b.id && a.status === b.status && a.conclusion === b.conclusion &&
    JSON.stringify(steps(a)) === JSON.stringify(steps(b));
}

async function readJobs(requestPage, path) {
  const rows = [];
  const seen = new Set();
  let total = null;
  for (let page = 1; page <= 10; page++) {
    const response = await requestPage(path + (path.includes("?") ? "&" : "?") + "per_page=" + PER_PAGE + "&page=" + page);
    if (!Array.isArray(response?.jobs) || !Number.isSafeInteger(response.total_count) ||
        response.total_count < 0 || (total != null && total !== response.total_count)) {
      throw new Error("Full CI Jobs API response malformed or changed while paginating");
    }
    total = response.total_count;
    if (response.jobs.length !== Math.min(PER_PAGE, total - rows.length) || rows.length > total) {
      throw new Error("Full CI Jobs API returned an incomplete page");
    }
    for (const row of response.jobs) {
      if (!validId(row?.id) || seen.has(row.id)) throw new Error("Full CI Jobs API job IDs are missing or duplicated");
      seen.add(row.id);
      rows.push(row);
    }
    if (rows.length === total) return rows;
  }
  throw new Error("Full CI Jobs API exceeded the pagination bound");
}

function verifyScope(rows, run, exactAttempt) {
  const keys = new Set();
  for (const job of rows) {
    if (job.run_id !== run.id || job.head_sha !== run.sha || !validId(job.run_attempt) ||
        job.run_attempt > run.attempt || (exactAttempt && job.run_attempt !== run.attempt) ||
        typeof job.name !== "string" || job.name.length === 0 ||
        job.status !== "completed" || typeof job.conclusion !== "string" ||
        !Array.isArray(job.steps) || keys.has(jobKey(job))) {
      throw new Error("Full CI job evidence is ambiguous or belongs to a different run, attempt or SHA");
    }
    keys.add(jobKey(job));
  }
}

export async function readFullCiAttempt(requestPage, repo, run, { allowPriorAttempts = true } = {}) {
  if (!validId(run.id) || !validId(run.attempt) || !SHA_RE.test(run.sha ?? "")) {
    throw new Error("Full CI run has no usable identity");
  }
  const path = "/repos/" + repo + "/actions/runs/" + run.id;
  const exact = await readJobs(requestPage, path + "/attempts/" + run.attempt + "/jobs");
  verifyScope(exact, run, true);
  if (!exact.length) throw new Error("Full CI attempt has no visible jobs");
  let result = exact;
  if (allowPriorAttempts && run.attempt > 1 && !FULL_CI_JOBS.every((name) => exact.some((j) => j.name === name))) {
    const all = await readJobs(requestPage, path + "/jobs?filter=all");
    verifyScope(all, run, false);
    const current = new Map(all.filter((j) => j.run_attempt === run.attempt).map((j) => [j.name, j]));
    if (current.size !== exact.length || exact.some((j) => !sameJob(current.get(j.name), j))) {
      throw new Error("Full CI attempt and all-attempt views disagree");
    }
    result = all;
  }
  const currentRun = await requestPage(path);
  if (currentRun?.id !== run.id || currentRun.run_attempt !== run.attempt ||
      currentRun.head_sha !== run.sha || currentRun.status !== "completed" ||
      currentRun.conclusion !== run.conclusion || currentRun.head_repository?.full_name !== repo ||
      currentRun.head_branch !== run.branch || currentRun.path?.split("@")[0] !== ".github/workflows/ci.yml") {
    throw new Error("Full CI run changed while its attempt was being checked");
  }
  return result;
}


const stepFailed = (job) => job.steps.some((step) => ["failure", "timed_out"].includes(step?.conclusion));
const negative = new Set(["failure", "skipped", "cancelled", "abandoned", "timed_out", "startup_failure", "action_required"]);

export function assessFullCiRun(run, rows) {
  const latest = new Map();
  for (const job of rows) {
    const prior = latest.get(job.name);
    if (prior == null || job.run_attempt > prior.run_attempt) latest.set(job.name, job);
  }
  const jobs = [...latest.values()];
  const result = (outcome, reasons, legacy = false) => ({ outcome, reasons, jobs, legacy });
  if (!["success", "failure"].includes(run.conclusion)) {
    return result("unverified", ["not a successful or failed terminal Full CI run"]);
  }
  const guardPresent = jobs.some((job) => job.steps.some((step) => step?.name === CHECKOUT_STEP));
  if (!guardPresent && latest.has("ci-summary")) {
    const reasons = jobs.filter((job) => FULL_CI_JOBS.includes(job.name) &&
      (stepFailed(job) || negative.has(job.conclusion)))
      .map((job) => job.name + ": " + (stepFailed(job) ? "step failure" : job.conclusion));
    if (reasons.length) return result("failure", reasons, true);
    if (run.conclusion === "success" && latest.get("ci-summary").conclusion === "success" &&
        FULL_CI_JOBS.every((name) => latest.get(name)?.conclusion === "success")) {
      // Old success is useful only as a historical resolution boundary,
      // never as verified evidence for Daily or an Issue close.
      return result("legacy-success", ["legacy summary, no per-lane checkout proof"], true);
    }
    return result("unverified", ["legacy Full CI lacks per-lane checkout proof"], true);
  }
  const reasons = [];
  for (const name of FULL_CI_JOBS) {
    const job = latest.get(name);
    if (job == null) {
      reasons.push(name + ": required lane missing");
      continue;
    }
    if (job.conclusion !== "success" || stepFailed(job)) {
      reasons.push(name + ": " + (job.conclusion === "success" ? "step failure" : job.conclusion));
      continue;
    }
    const proof = job.steps.filter((step) => step?.name === CHECKOUT_STEP);
    if (proof.length !== 1 || proof[0].status !== "completed" || proof[0].conclusion !== "success") {
      reasons.push(name + ": successful checkout proof missing");
    }
  }
  for (const job of jobs) {
    if (!FULL_CI_JOBS.includes(job.name)) reasons.push(job.name + ": unexpected Full CI lane");
  }
  if (reasons.length) return result("failure", reasons);
  return run.conclusion === "success" ? result("verified", []) :
    result("unverified", ["native failure did not identify a failed required lane"]);
}
