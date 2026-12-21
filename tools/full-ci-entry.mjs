// Proof adapter at the exported client boundaries of the pinned Ruviform
// Daily/Tracker. Shared code owns dispatch, ordering, markers and writes.
import { execFileSync } from "node:child_process";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { assessFullCiRun, readFullCiAttempt } from "./full-ci-proof.mjs";

const SHA = /^[0-9a-f]{40}$/;
const PATH = ".github/workflows/ci.yml";
const MAX_PROOFS = 12;
const needsProof = (raw) => raw?.status === "completed" && ["success", "failure"].includes(raw.conclusion);
const attemptKey = (raw) => [raw.id, raw.run_attempt, raw.head_sha].join(":");
const neutral = (raw) => ({ ...raw, conclusion: "neutral" });

export function proofReader(repo, requestPage, { assessObservedLeg } = {}) {
  const observations = [];
  function identity(raw, branch) {
    if (raw.head_repository?.full_name !== repo || raw.head_repository.fork === true ||
        raw.head_branch !== branch || raw.path?.split("@")[0] !== PATH ||
        raw.status !== "completed" || !SHA.test(raw.head_sha ?? "")) {
      throw new Error("Full CI row has no trusted repository, ref, workflow or SHA");
    }
    return { id: raw.id, attempt: raw.run_attempt, sha: raw.head_sha, branch, conclusion: raw.conclusion };
  }
  const reason = (error) => String(error.message).split("\n")[0];
  const observe = (raw, outcome, reasons, observedJobs) => observations.push({
    id: raw.id, attempt: raw.run_attempt, sha: raw.head_sha, outcome, reasons,
    ...(observedJobs ? { nativeConclusion: raw.conclusion, observedJobs } : {}),
  });
  return {
    observations,
    async verify(raw, branch) {
      let verdict;
      try {
        if (!needsProof(raw)) throw new Error("Full CI row has no admissible proof conclusion");
        const run = identity(raw, branch);
        verdict = assessFullCiRun(run, await readFullCiAttempt(requestPage, repo, run), { assessObservedLeg });
      } catch (error) {
        verdict = { outcome: "unknown", reasons: [reason(error)], jobs: [] };
      }
      observe(raw, verdict.outcome, verdict.reasons, verdict.observedJobs);
      return verdict;
    },
    async failureJobs(raw, branch) {
      // Optional diagnostics for a native timeout/startup failure. The
      // terminal result remains valid if its exact Jobs view is unavailable.
      try {
        const run = identity(raw, branch);
        const jobs = await readFullCiAttempt(requestPage, repo, run, { allowPriorAttempts: false });
        observe(raw, "failure-jobs-exact", []);
        return jobs;
      } catch (error) {
        observe(raw, "failure-jobs-unavailable", [reason(error)]);
        return [];
      }
    },
  };
}

function normalize(raw, verdict) {
  if (verdict.outcome === "verified") {
    // Only the explicit packed generation may carry a proven observed-only
    // failure through the shared Daily/Tracker success vocabulary.
    return ["v5", "v6", "v7", "v8", "v9", "v10"].includes(verdict.generation) && raw.conclusion === "failure" ? { ...raw, conclusion: "success" } : raw;
  }
  if (verdict.outcome === "failure") return { ...raw, conclusion: "failure" };
  if (verdict.outcome === "unknown") return { ...raw, conclusion: null };
  return neutral(raw);
}

export function dailyClient(shared, client, cfg, proof) {
  let mainSha;
  return {
    ...client,
    async getRefSha(ref) {
      mainSha = await client.getRefSha(ref);
      return mainSha;
    },
    async listRuns(options) {
      const list = await client.listRuns(options);
      const decision = shared.decide({
        mainSha, mainRef: cfg.mainRef, autoActors: cfg.autoActors,
        maxAutoDispatches: cfg.maxAutoDispatches, runs: list.runs,
      });
      const latest = decision.latest;
      let verified;
      if (!list.truncated && !decision.inFlight.length && !decision.unidentifiable.length && needsProof(latest)) {
        verified = normalize(latest, await proof.verify(latest, cfg.mainRef));
      }
      return {
        ...list,
        // Never let Latest Verified in the old JSON/summary pick a raw
        // green row from another SHA or an unexamined earlier attempt.
        runs: list.runs.map((row) => row === latest && verified != null ? verified :
          row?.conclusion === "success" ? neutral(row) : row),
      };
    },
  };
}

function refOf(run) {
  return { runId: run.id, attempt: run.attempt, updatedAt: run.updatedAt };
}

// Inspect the decisive history frontier, not every run the repository ever
// ran. Once a proven failure is reached, an older success cannot cover it.
export async function runTracker(shared, { payload, client, scope, reconcile, proof }) {
  const initial = reconcile ? null : shared.classifyRun(payload, scope);
  if (initial?.kind === "skip") return shared.run({ payload, client, scope, reconcile, proofSource: "validated-client" });
  const issues = await client.listOpenIssues(scope.label);
  const marked = shared.mergeMarkerStates(issues.filter((issue) => issue.pull_request == null)
    .map((issue) => shared.parseMarker(issue.body))
    .filter((marker) => marker != null && shared.scopeMatches(marker.scope, scope))
    .map((marker) => marker.state));
  const known = marked?.failure;
  const rawHistory = await client.getRunHistory({ workflowFile: scope.workflowFile, branch: scope.branch });
  if (!Array.isArray(rawHistory)) throw new Error("Full CI history unavailable");
  const originalEvent = payload?.workflow_run;
  const records = new Map();
  for (const row of [...rawHistory, ...(initial?.run ? [originalEvent] : [])]) {
    const parsed = shared.classifyHistoryRecord(row, scope);
    if (parsed.disposition !== "in") continue;
    const { run } = parsed;
    const old = records.get(run.id);
    if (old?.run.attempt === run.attempt && (old.run.sha !== run.sha ||
        (old.run.status === "completed" && run.status === "completed" && old.run.conclusion !== run.conclusion))) {
      throw new Error("Full CI history and event disagree about one attempt");
    }
    if (old == null || run.attempt > old.run.attempt) records.set(run.id, { row, run });
  }
  const sorted = [...records.values()].sort((a, b) =>
    b.run.updatedAt.localeCompare(a.run.updatedAt) || b.run.id - a.run.id);
  const normalized = new Map();
  const uncertified = new Set();
  const jobsById = new Map();
  const nativeFailures = new Map();
  const legacyRecoveries = [];
  let inspected = 0;
  let failureAt;
  let newestVerified;

  for (const { row, run } of sorted) {
    if (failureAt != null && run.updatedAt < failureAt) break;
    // The shared tracker already carries earlier failure evidence in the
    // marker; a new proven success need not query retired old job records.
    if (known && shared.compareRunOrder(run, known) === "stale") break;
    if (known?.runId === run.id && (known.attempt ?? 1) === run.attempt &&
        known.sha === run.sha && shared.kindOfConclusion(row.conclusion) === "failure") {
      normalized.set(attemptKey(row), row);
      failureAt = run.updatedAt;
      continue;
    }
    if (!needsProof(row)) {
      if (shared.kindOfConclusion(row.conclusion) === "failure") {
        nativeFailures.set(row.id, row);
        failureAt = run.updatedAt;
      }
      continue;
    }
    // A strictly older raw green cannot outrank a verified newer one. Keep
    // it neutral, not unknown: a retired Jobs response for that green cannot
    // invalidate coverage already established by the newer positive proof.
    // Still inspect negative runs and ambiguous ordering; the shared tracker
    // retains ancestry, pending-run, and current-main checks.
    if (row.conclusion === "success" && newestVerified &&
        shared.compareRunOrder(newestVerified, refOf(run)) === "newer") continue;
    if (++inspected > MAX_PROOFS) throw new Error("Full CI proof budget exhausted; no Issue action taken");
    const verdict = await proof.verify(row, scope.branch);
    normalized.set(attemptKey(row), normalize(row, verdict));
    if (verdict.outcome === "verified" && newestVerified == null) newestVerified = run;
    if (verdict.outcome === "unknown") uncertified.add(attemptKey(row));
    if (verdict.outcome === "legacy-success") {
      legacyRecoveries.push(run);
    }
    if (verdict.outcome === "failure") {
      let resolvedInLegacy = false;
      let legacyCoverageUnknown = false;
      if (verdict.legacy) {
        for (const recovery of legacyRecoveries) {
          if (shared.compareRunOrder(recovery, refOf(run)) !== "newer") continue;
          // A legacy-success ceiling prevents resurrecting a failure resolved
          // before rollout. It is never passed to the old tracker as success
          // and cannot close an existing Issue by itself.
          let coverage;
          try {
            coverage = await client.compareCommits(run.sha, recovery.sha);
          } catch {
            legacyCoverageUnknown = true;
            continue;
          }
          if (coverage === "identical" || coverage === "ahead") {
            resolvedInLegacy = true;
            break;
          }
          if (coverage !== "behind" && coverage !== "diverged") legacyCoverageUnknown = true;
        }
      }
      if (resolvedInLegacy) normalized.set(attemptKey(row), neutral(row));
      else if (legacyCoverageUnknown) {
        normalized.set(attemptKey(row), { ...row, conclusion: null });
        uncertified.add(attemptKey(row));
      } else {
        jobsById.set(row.id, verdict.jobs);
        failureAt = run.updatedAt;
      }
    }
  }

  const safeRow = (row) => {
    if (shared.classifyHistoryRecord(row, scope).disposition !== "in") return row;
    const current = records.get(row.id)?.row;
    if (current && row.run_attempt < current.run_attempt && needsProof(row)) return neutral(row);
    return normalized.get(attemptKey(row)) ?? (needsProof(row) ? neutral(row) : row);
  };
  const unseen = initial?.run && uncertified.has(attemptKey(originalEvent)) &&
    !rawHistory.some((row) => row != null && attemptKey(row) === attemptKey(originalEvent));
  const projectedHistory = [...rawHistory, ...(unseen ? [originalEvent] : [])].map((row) =>
    row != null && uncertified.has(attemptKey(row))
      // The shared tracker must see incomplete evidence, not a conclusively
      // operational result. Retain ordering and scope but withhold its SHA.
      ? { ...row, head_sha: null } : safeRow(row));
  return shared.run({
    proofSource: "validated-client",
    payload: initial?.run ? { ...payload, workflow_run: safeRow(originalEvent) } : payload,
    client: {
      ...client,
      async listOpenIssues() { return issues; },
      async getRunHistory() { return projectedHistory; },
      async getRunJobs(id) {
        const native = nativeFailures.get(id);
        if (native && !jobsById.has(id)) return await proof.failureJobs?.(native, scope.branch) ?? [];
        // Never fall back to the shared client's unpinned latest Jobs view.
        return jobsById.get(id) ?? [];
      },
    },
    scope, reconcile,
  });
}

function trackerSummary(result) {
  const { scope, classified, effective, canonical, mainHead, applied } = result;
  return [
    "## ci-issue-tracker", "",
    "- mode: " + result.mode,
    "- scope: " + [scope.repo, scope.workflow, scope.branch].join(" × "),
    "- trigger run: " + (classified.run ? classified.run.id + "a" + classified.run.attempt + " · " + classified.run.sha : "-"),
    "- classified: " + classified.kind + (classified.reason ? " (" + classified.reason + ")" : ""),
    "- newest evidence: " + (effective?.run ? effective.run.id + "a" + effective.run.attempt + " · " + effective.kind + (effective.ambiguous ? " (ambiguous ordering)" : "") : "-"),
    "- current main head: " + (mainHead ?? "?"),
    "- canonical issue: " + (canonical == null ? "none" : "#" + canonical), "",
    "| action | detail |", "| --- | --- |",
    ...applied.map((action) => "| " + action.type + " | " + (action.issue == null ? "" : "#" + action.issue + " ") +
      (action.reason ?? "") + (action.recovery ? "recovered at " + action.recovery.sha : "") + " |"),
    "",
  ].join("\n");
}

function apiReader(env) {
  const auth = { ...env, GH_TOKEN: env.GH_TOKEN ?? env.GITHUB_TOKEN };
  return async (path) => JSON.parse(execFileSync("gh", ["api", path.slice(1)], {
    env: auth, encoding: "utf8", timeout: 30000, maxBuffer: 8 * 1024 * 1024,
  }));
}

function writeReport(report, summary, { path, summaryPath }) {
  console.log(summary);
  if (path) writeFileSync(path, JSON.stringify(report, null, 2) + "\n");
  if (summaryPath) appendFileSync(summaryPath, summary + "\n");
}

async function main(argv, env) {
  const [, , mode, ...args] = argv;
  const sharedArgv = [...argv.slice(0, 2), ...args];
  if (mode === "daily") {
    const shared = await import("../.ci-shared/ruviform/ci/daily/decide.mjs");
    const cfg = shared.resolveConfig(sharedArgv, env);
    if (cfg.fixture || cfg.help || !cfg.token || !cfg.repo || cfg.workflow !== "ci.yml") {
      throw new Error("Daily workflow requires its configured ci.yml, repository and GitHub auth");
    }
    const { assessObservedLeg } = await import("../.ci-shared/ruviform/ci/provenance/full-ci.mjs");
    const proof = proofReader(cfg.repo, apiReader(env), { assessObservedLeg });
    const result = await shared.execute({
      ...cfg,
      // The programmatic upstream interface prevents applying Ruviform's
      // job inventory to already checked Synvelis run rows.
      proofSource: "validated-client",
      client: dailyClient(shared, shared.createGitHubClient(cfg), cfg, proof),
      sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
      now: () => new Date().toISOString(),
    });
    for (const warning of result.warnings) console.log("::warning::" + warning);
    const macObservations = proof.observations.flatMap(({ id, attempt, observedJobs }) =>
      (observedJobs ?? []).map((job) => ({ id, attempt, ...job })));
    for (const mac of macObservations.filter((job) => job.conclusion !== "success")) {
      console.log(`::warning::Observed ${mac.name}: ${mac.conclusion} (run ${mac.id}a${mac.attempt}).`);
    }
    const macSummary = macObservations.length
      ? "\n### macOS observed (non-blocking)\n" + macObservations.map((mac) =>
        `- Run ${mac.id}a${mac.attempt} · ${mac.name}: ${mac.conclusion}`).join("\n") : "";
    writeReport({ ...result.report, fullCiProof: proof.observations }, shared.markdownSummary(result.report) + macSummary, {
      path: cfg.reportPath, summaryPath: cfg.summaryPath,
    });
    return result.exitCode;
  }
  if (mode !== "tracker") throw new Error("entrypoint must be daily or tracker");
  const shared = await import("../.ci-shared/ruviform/ci/tracker/tracker.mjs");
  const parsed = shared.parseTrackerArgs(sharedArgv, env);
  if (!parsed.ok || parsed.help) throw new Error(parsed.error ?? "Tracker workflow requires its configured arguments");
  const { args: cfg } = parsed;
  const scope = {
    ...shared.defaultScope(cfg.repo), workflow: cfg.workflow,
    workflowFile: cfg.workflowFile ?? cfg.workflow + ".yml", branch: cfg.branch, label: cfg.label,
  };
  if (scope.workflow !== "ci" || scope.workflowFile !== "ci.yml") throw new Error("Tracker adapter only accepts ci.yml");
  const reconcile = cfg.mode === "reconcile";
  const proof = proofReader(cfg.repo, apiReader(env));
  const result = await runTracker(shared, {
    payload: reconcile ? null : JSON.parse(readFileSync(cfg.event, "utf8")),
    client: shared.makeGhClient({ repo: cfg.repo }), scope, reconcile, proof,
  });
  const report = {
    schemaVersion: 1, kind: "ci-issue-tracker", mode: result.mode, repo: cfg.repo,
    scope: { workflow: scope.workflow, branch: scope.branch, label: scope.label },
    classified: result.classified, effective: result.effective, canonical: result.canonical,
    mainHead: result.mainHead, actions: result.applied, generatedAt: new Date().toISOString(),
    fullCiProof: proof.observations,
  };
  writeReport(report, trackerSummary(result), { path: cfg.report, summaryPath: cfg.summary ?? env.GITHUB_STEP_SUMMARY });
  return 0;
}

if (process.argv[1] != null && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    process.exitCode = await main(process.argv, process.env);
  } catch (error) {
    console.error("error: " + error.message);
    process.exitCode = 1;
  }
}
