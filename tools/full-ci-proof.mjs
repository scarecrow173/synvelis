// Current Full CI checks 9 native/dependency lanes. The checkout step is versioned
// so a partial rerun cannot combine different historical job contracts.
export const CHECKOUT_STEP = "Verify actual checkout SHA (v3)";
export const V4_CHECKOUT_STEP = "Verify actual checkout SHA (v4)";
export const V5_CHECKOUT_STEP = "Verify actual checkout SHA (v5)";
const V2_CHECKOUT_STEP = "Verify actual checkout SHA (v2)";
const PREVIOUS_CHECKOUT_STEP = "Verify actual checkout SHA (v1)";
export const V2_JOBS = Object.freeze([
  "verify (ubuntu-latest)", "verify (windows-latest)", "verify-macos",
  "rt-verify",
  "gw10-verify (ubuntu-latest)", "gw10-verify (windows-latest)", "gw10-verify-macos",
  "msrv-verify",
  "ui-verify (ubuntu-latest)", "ui-verify (windows-latest)", "ui-verify-macos",
  "dep-guard",
]);
export const FULL_CI_JOBS = Object.freeze(V2_JOBS.filter((name) => !name.startsWith("ui-verify")));
// v4 is accepted before any workflow starts emitting it. The guard moves
// into the Linux verify job; a green job without the guard steps is not proof.
export const V4_JOBS = Object.freeze(FULL_CI_JOBS.filter((name) => name !== "dep-guard"));
export const V4_DEP_STEPS = Object.freeze([
  "Enforce branch-follow manifest for ruviform deps",
  "Fetch deps with locked lockfile",
  "Single-SHA ruviform lockfile guard",
]);
export const V6_CHECKOUT_STEP = "Verify actual checkout SHA (v6)";
export const V5_REQUIRED_JOBS = Object.freeze([
  "verify (ubuntu-latest)", "verify (windows-latest)",
  "gw10-verify (ubuntu-latest)", "gw10-verify (windows-latest)", "msrv-verify",
]);
export const V5_OBSERVED_JOB = "verify-macos";
const CHECK_STEPS_COVERED_BY_LINUX_LINT = Object.freeze([
  "Type-check workspace (mise run check-full)",
  "Check synvelis-app native feature (mise run check-app-native)",
  "Check synvelis-app gpui-test feature (mise run check-app-gpui)",
]);
const V5_VERIFY_CHECKS = Object.freeze([
  "Verify shared Ruviform dependency contract",
  "Type-check workspace (mise run check-full)",
  "Test workspace (mise run test-full)",
  "Check synvelis-app native feature (mise run check-app-native)",
  "Build synvelis-native bin (mise run build-app-native)",
  "Check synvelis-app gpui-test feature (mise run check-app-gpui)",
  "Require non-empty gpui-test scenario selection",
  "Test synvelis-app gpui-test feature (mise run test-app-gpui)",
  "Test synvelis-recording real-device headless (mise run test-recording-real-device-headless)",
  "Assert Cargo.lock unchanged",
  "Record lane evidence",
]);
const V5_GW10_CHECKS = Object.freeze([
  "Verify shared Ruviform dependency contract",
  "Run GW-10 evidence-gated harness (mise run gw10)",
  "Record lane evidence",
]);
export const V5_PACKED_STEPS = Object.freeze({
  "verify (ubuntu-latest)": Object.freeze([
    ...V5_VERIFY_CHECKS,
    "Fetch deps with locked lockfile",
    "Check config files with prek",
    "Lint workflows (mise run lint-actions)",
    "Verify tracked inputs and Full CI proof",
    "Check formatting (mise run fmt-check)",
    "Lint workspace (mise run lint-full)",
    "Install Linux audio/GPUI native dependencies",
    "Lint synvelis-app native feature (mise run lint-app-native)",
    "Lint synvelis-app gpui-test feature (mise run lint-app-gpui)",
    "Require non-empty rt_ contract test selection",
    "Run RT contract tests (mise run test-rt)",
    "Audit unused Rust dependencies (cargo machete)",
  ]),
  "verify (windows-latest)": V5_VERIFY_CHECKS,
  "gw10-verify (ubuntu-latest)": V5_GW10_CHECKS,
  "gw10-verify (windows-latest)": V5_GW10_CHECKS,
  "msrv-verify": Object.freeze([
    "Verify shared Ruviform dependency contract",
    "Test workspace under MSRV (mise run test-msrv)",
    "Record lane evidence",
  ]),
});
export const V6_PACKED_STEPS = Object.freeze({
  ...V5_PACKED_STEPS,
  "verify (ubuntu-latest)": Object.freeze(V5_PACKED_STEPS["verify (ubuntu-latest)"].filter(
    step => !CHECK_STEPS_COVERED_BY_LINUX_LINT.includes(step),
  )),
});
export const V7_CHECKOUT_STEP = "Verify actual checkout SHA (v7)";
export const V7_PACKED_STEPS = Object.freeze({
  ...V6_PACKED_STEPS,
  "verify (ubuntu-latest)": Object.freeze([
    ...V6_PACKED_STEPS["verify (ubuntu-latest)"],
    "Check headless dependency boundary",
    "Verify formal recovery ordering model",
    "Verify native-dock blocker negative controls",
    "Verify VCS write timeout",
    "Lint synvelis-app uitest feature",
    "Test synvelis-app uitest feature",
    "Test synvelis-app product headless scenarios",
    "Test synvelis-app product offscreen frames",
  ]),
  "verify (windows-latest)": Object.freeze([
    ...V6_PACKED_STEPS["verify (windows-latest)"],
    "Test synvelis-app product headless scenarios",
  ]),
});
export const V8_CHECKOUT_STEP = "Verify actual checkout SHA (v8)";
export const V8_PACKED_STEPS = Object.freeze({
  ...V7_PACKED_STEPS,
  "verify (ubuntu-latest)": Object.freeze([
    ...V7_PACKED_STEPS["verify (ubuntu-latest)"],
    "Test locked Plugin Catalog real ABI",
    "Test independent PC-C4 mutation controls",
    "Test locked PC-C4 real ABI cases",
  ]),
  "verify (windows-latest)": Object.freeze([
    ...V7_PACKED_STEPS["verify (windows-latest)"],
    "Test locked Plugin Catalog real ABI",
    "Test independent PC-C4 mutation controls",
    "Test locked PC-C4 real ABI cases",
  ]),
});
export const V9_CHECKOUT_STEP = "Verify actual checkout SHA (v9)";
export const V9_PACKED_STEPS = Object.freeze({
  ...V8_PACKED_STEPS,
  "verify (ubuntu-latest)": [...V8_PACKED_STEPS["verify (ubuntu-latest)"], "Test locked TIM-03 scheduled transport real ABI matrix"],
  "verify (windows-latest)": [...V8_PACKED_STEPS["verify (windows-latest)"], "Test locked TIM-03 scheduled transport real ABI matrix"],
});
export const V10_CHECKOUT_STEP = "Verify actual checkout SHA (v10)";
export const V10_PACKED_STEPS = Object.freeze({
  ...V9_PACKED_STEPS,
  "verify (ubuntu-latest)": [...V9_PACKED_STEPS["verify (ubuntu-latest)"], "Test locked TIM-04 state and offline PCM real ABI"],
  "verify (windows-latest)": [...V9_PACKED_STEPS["verify (windows-latest)"], "Test locked TIM-04 state and offline PCM real ABI"],
});
const isPacked = generation => ["v5", "v6", "v7", "v8", "v9", "v10"].includes(generation);
const EVIDENCE_JOBS = [...V2_JOBS, "evidence"];
const SUMMARY_JOBS = [...EVIDENCE_JOBS, "ci-summary"];

function profile(jobs) {
  const names = new Set(jobs.map((job) => job.name));
  const hasStep = (name) => jobs.some((job) => job.steps.some((step) => step?.name === name));
  const v1 = hasStep(PREVIOUS_CHECKOUT_STEP);
  const v2 = hasStep(V2_CHECKOUT_STEP);
  const v3 = hasStep(CHECKOUT_STEP);
  const v4 = hasStep(V4_CHECKOUT_STEP);
  const v5 = hasStep(V5_CHECKOUT_STEP);
  const summary = names.has("ci-summary");
  const evidence = names.has("evidence");
  if ((v3 && (v2 || v1 || summary || evidence)) || (v2 && (v1 || summary || evidence)) || (v1 && summary)) return "mixed";
  if (v4 && (v3 || v2 || v1 || summary || evidence)) return "mixed";
  if (v5 && (v4 || v3 || v2 || v1 || summary || evidence)) return "mixed";
  if (hasStep(V10_CHECKOUT_STEP)) return hasStep(V9_CHECKOUT_STEP) || hasStep(V8_CHECKOUT_STEP) || hasStep(V7_CHECKOUT_STEP) || hasStep(V6_CHECKOUT_STEP) || v5 || v4 || v3 || v2 || v1 || summary || evidence ? "mixed" : "v10";
  if (hasStep(V9_CHECKOUT_STEP)) return hasStep(V8_CHECKOUT_STEP) || hasStep(V7_CHECKOUT_STEP) || hasStep(V6_CHECKOUT_STEP) || v5 || v4 || v3 || v2 || v1 || summary || evidence ? "mixed" : "v9";
  if (hasStep(V8_CHECKOUT_STEP)) return hasStep(V7_CHECKOUT_STEP) || hasStep(V6_CHECKOUT_STEP) || v5 || v4 || v3 || v2 || v1 || summary || evidence ? "mixed" : "v8";
  if (hasStep(V7_CHECKOUT_STEP)) return hasStep(V6_CHECKOUT_STEP) || v5 || v4 || v3 || v2 || v1 || summary || evidence ? "mixed" : "v7";
  if (hasStep(V6_CHECKOUT_STEP)) return v5 || v4 || v3 || v2 || v1 || summary || evidence ? "mixed" : "v6";
  if (v5) return "v5";
  if (v4) return "v4";
  if (v3) return "current";
  if (v2) return "v2";
  if (summary) return "summary";
  if (v1 || (evidence && names.size > 1 && [...names].every((name) => EVIDENCE_JOBS.includes(name)))) return "evidence";
  // A v2 job may not reach checkout, and a historical rerun may leave
  // its distinct aggregate jobs in earlier attempts. Neither profile can
  // be inferred from the unmarked real jobs alone.
  return "unmarked";
}

function requiredJobs(profile) {
  if (isPacked(profile)) return V5_REQUIRED_JOBS;
  if (profile === "v4") return V4_JOBS;
  if (profile === "v2") return V2_JOBS;
  if (profile === "summary") return SUMMARY_JOBS;
  if (profile === "evidence") return EVIDENCE_JOBS;
  return FULL_CI_JOBS;
}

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
  const exactProfile = profile(exact);
  if (allowPriorAttempts && run.attempt > 1 && (exactProfile === "unmarked" || isPacked(exactProfile) ||
      !requiredJobs(exactProfile).every((name) => exact.some((j) => j.name === name)))) {
    const all = await readJobs(requestPage, path + "/jobs?filter=all");
    verifyScope(all, run, false);
    // A complete-looking latest view can omit an entire earlier attempt.
    // For the opt-in packed generation, do not inherit older green jobs
    // across such a gap: the missing attempt could contain a newer failure.
    // verifyScope already guarantees every attempt is between 1 and current.
    if (all.some(job => job.steps.some(step => [V5_CHECKOUT_STEP, V6_CHECKOUT_STEP, V7_CHECKOUT_STEP, V8_CHECKOUT_STEP, V9_CHECKOUT_STEP, V10_CHECKOUT_STEP].includes(step?.name))) &&
        new Set(all.map(job => job.run_attempt)).size !== run.attempt) {
      throw new Error("packed Full CI history is missing an attempt");
    }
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

export function assessFullCiRun(run, rows, { assessObservedLeg } = {}) {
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
  const era = profile(rows);
  if (era === "mixed") {
    return result("failure", ["mixed Full CI job or checkout-proof generations"]);
  }
  const checkoutPassed = (job, stepName) => {
    const proof = job.steps.filter((step) => step?.name === stepName);
    return proof.length === 1 && proof[0].status === "completed" && proof[0].conclusion === "success";
  };
  if (era === "summary" || era === "evidence") {
    // Historical aggregate failures are not failed product verification.
    // Native leg failures are still actionable, and a complete historical
    // green is only a boundary for suppressing already-resolved history.
    const reasons = jobs.filter((job) => V2_JOBS.includes(job.name) &&
      (stepFailed(job) || negative.has(job.conclusion)))
      .map((job) => job.name + ": " + (stepFailed(job) ? "step failure" : job.conclusion));
    if (reasons.length) return result("failure", reasons, true);
    const expected = requiredJobs(era);
    if (run.conclusion === "success" && latest.size === expected.length &&
        expected.every((name) => {
          const job = latest.get(name);
          return job?.conclusion === "success" && !stepFailed(job) &&
            (era === "summary" || checkoutPassed(job, PREVIOUS_CHECKOUT_STEP));
        })) {
      return result("legacy-success", ["historical " + era + " workflow, not current Full CI proof"], true);
    }
    return result("unverified", ["historical " + era + " workflow lacks complete success evidence"], true);
  }
  const reasons = [];
  const required = requiredJobs(era);
  const packedCheckout = era === "v10" ? V10_CHECKOUT_STEP : era === "v9" ? V9_CHECKOUT_STEP : era === "v8" ? V8_CHECKOUT_STEP : era === "v7" ? V7_CHECKOUT_STEP : era === "v6" ? V6_CHECKOUT_STEP : V5_CHECKOUT_STEP;
  const packedSteps = era === "v10" ? V10_PACKED_STEPS : era === "v9" ? V9_PACKED_STEPS : era === "v8" ? V8_PACKED_STEPS : era === "v7" ? V7_PACKED_STEPS : era === "v6" ? V6_PACKED_STEPS : V5_PACKED_STEPS;
  const observedJobs = [];
  if (isPacked(era)) {
    if (typeof assessObservedLeg !== "function") {
      return result("unverified", ["packed Full CI needs the pinned observed-leg evidence reader"]);
    }
    const mac = assessObservedLeg(jobs, { name: V5_OBSERVED_JOB, checkoutStep: packedCheckout });
    const terminals = new Set(["success", "failure", "timed_out", "cancelled", "skipped", "abandoned",
      "startup_failure", "action_required", "missing", "unverified"]);
    if (mac?.name !== V5_OBSERVED_JOB || !terminals.has(mac.conclusion)) {
      return result("unverified", ["packed Full CI has malformed observed-leg evidence"]);
    }
    observedJobs.push(mac);
  }
  const withObserved = (outcome, details) => isPacked(era)
    ? { ...result(outcome, details), generation: era, observedJobs }
    : result(outcome, details);

  for (const name of required) {
    const job = latest.get(name);
    if (job == null) {
      reasons.push(name + ": required lane missing");
      continue;
    }
    if (job.conclusion !== "success" || stepFailed(job)) {
      reasons.push(name + ": " + (job.conclusion === "success" ? "step failure" : job.conclusion));
      continue;
    }
    const checkoutStep = isPacked(era) ? packedCheckout : era === "v4" ? V4_CHECKOUT_STEP : era === "v2" ? V2_CHECKOUT_STEP : CHECKOUT_STEP;
    if (!checkoutPassed(job, checkoutStep)) {
      reasons.push(name + ": successful checkout proof missing");
    }
    if (isPacked(era)) {
      for (const proofStep of packedSteps[name]) {
        if (!checkoutPassed(job, proofStep)) reasons.push(name + ": packed check not successful: " + proofStep);
      }
    }
    if (era === "v4" && name === "verify (ubuntu-latest)") {
      for (const depStep of V4_DEP_STEPS) {
        if (!checkoutPassed(job, depStep)) reasons.push(name + ": required dependency step not successful: " + depStep);
      }
    }
  }
  for (const job of jobs) {
    if (!required.includes(job.name) && !(isPacked(era) && job.name === V5_OBSERVED_JOB)) {
      reasons.push(job.name + ": unexpected Full CI lane");
    }
  }
  if (reasons.length) return withObserved("failure", reasons);
  if (run.conclusion === "success") return withObserved("verified", []);
  // Do not infer a cause from absence, a skip, or a different outer result.
  // The exact known Mac-only failure may explain an otherwise proven pack.
  const mac = observedJobs[0];
  if (isPacked(era) && ["failure", "timed_out"].includes(mac?.conclusion) &&
      mac.reportedConclusion === mac.conclusion &&
      latest.get(V5_OBSERVED_JOB)?.run_attempt === run.attempt &&
      latest.get(V5_OBSERVED_JOB)?.conclusion === mac.reportedConclusion) {
    return withObserved("verified", []);
  }
  return withObserved("unverified", ["native failure did not identify a failed required lane"]);
}
