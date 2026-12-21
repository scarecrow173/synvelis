import assert from "node:assert/strict";
import { test } from "node:test";
import * as daily from "../.ci-shared/ruviform/ci/daily/decide.mjs";
import * as tracker from "../.ci-shared/ruviform/ci/tracker/tracker.mjs";
import { dailyClient, proofReader, runTracker } from "./full-ci-entry.mjs";
import { CHECKOUT_STEP, FULL_CI_JOBS, V2_JOBS } from "./full-ci-proof.mjs";

const repo = "scarecrow173/synvelis";
const sha = "a".repeat(40);
const other = "b".repeat(40);
const now = () => "2026-12-19T15:00:00Z";
const scope = tracker.defaultScope(repo);
const raw = (id, head_sha = sha, conclusion = "success", extra = {}) => ({
  id, head_sha, conclusion, head_branch: "main", head_repository: { full_name: repo, fork: false },
  repository: { full_name: repo }, name: "ci", path: ".github/workflows/ci.yml",
  event: "workflow_dispatch", status: "completed", run_attempt: 1,
  created_at: `2026-12-19T10:${String(id).padStart(2, "0")}:00Z`,
  run_started_at: `2026-12-19T10:${String(id).padStart(2, "0")}:00Z`,
  updated_at: `2026-12-19T10:${String(id).padStart(2, "0")}:30Z`,
  actor: { login: "maintainer" }, triggering_actor: { login: "maintainer" },
  html_url: "https://github.com/" + repo + "/actions/runs/" + id,
  ...extra,
});
const terminal = (outcome, extra = {}) => ({ outcome, jobs: [], reasons: [], ...extra });

async function decide(runs, mainSha, verify) {
  const config = {
    repo, workflow: "ci.yml", proofSource: "validated-client", mainRef: "main", maxAutoDispatches: 2,
    maxPages: 10, maxRechecks: 2, autoActors: ["github-actions[bot]"],
    confirmTimeoutMs: 120_000, confirmIntervalMs: 15_000, dryRun: true,
    now, sleep: async () => {},
  };
  const client = {
    async getRefSha() { return mainSha; },
    async listRuns() { return { runs, truncated: false }; },
    async getFullCiAttempt() { assert.fail("do not recertify Synvelis rows against the Ruviform inventory"); },
    async dispatch() { assert.fail("offline fixture must not dispatch"); },
  };
  return daily.execute({ ...config, client: dailyClient(daily, client, config, { verify }) });
}

test("Daily skips only a proven current SHA", async () => {
  const current = raw(4);
  const result = await decide([current], sha, async (row) => {
    assert.equal(row, current);
    return terminal("verified");
  });
  assert.equal(result.outcome, "skip-verified");
  assert.equal(result.report.latestVerified.headSha, sha);
});

for (const generation of ["v5", "v6", "v7", "v8", "v9", "v10"]) test(generation + " Daily skips a proven Mac-only failure", async () => {
  const current = raw(4, sha, "failure");
  const result = await decide([raw(3), current], sha, async (row) => {
    assert.equal(row, current);
    return {
      ...terminal("verified"),
      generation,
      observedJobs: [{ name: "verify-macos", conclusion: "failure", reportedConclusion: "failure" }],
    };
  });
  assert.equal(result.outcome, "skip-verified");
  assert.equal(result.report.latestVerified.headSha, sha);
  const old = await decide([current], sha, async () => terminal("unverified"));
  assert.notEqual(old.outcome, "skip-verified");
});

test("old-SHA green Jobs error does not block a new SHA dispatch", async () => {
  const result = await decide([raw(4)], other, async () => {
    assert.fail("an old SHA must not consume a proof request");
  });
  assert.equal(result.outcome, "dry-run");
  assert.equal(result.report.latestVerified, null);
  assert.equal(result.report.decisionSha, other);
});

test("Daily cannot skip on native green, legacy green or an unavailable Jobs result", async () => {
  for (const [proof, expected] of [["failure", "dry-run"], ["legacy-success", "dry-run"], ["unknown", "hold-unknown"]]) {
    const result = await decide([raw(4)], sha, async () => terminal(proof));
    assert.equal(result.outcome, expected, proof);
    assert.equal(result.report.latestVerified, null);
  }
});

test("Jobs transport uncertainty stays unknown and cannot produce verification", async () => {
  const proof = proofReader(repo, async () => { throw new Error("API temporarily unavailable"); });
  const verdict = await proof.verify(raw(4), "main");
  assert.equal(verdict.outcome, "unknown");
  assert.deepEqual(proof.observations.map((row) => row.outcome), ["unknown"]);
});

function marker(failed) {
  const ref = { runId: failed.id, attempt: failed.run_attempt, updatedAt: failed.updated_at };
  return {
    number: 1110,
    body: tracker.renderMarker(scope, {
      latest: ref,
      failure: { ...ref, sha: failed.head_sha, runUrl: failed.html_url, conclusion: "failure",
        firstSha: failed.head_sha, firstAt: failed.updated_at, lastAt: failed.updated_at, jobs: [] },
      history: [], operationalNote: null,
    }),
  };
}

function trackerClient(runs, { issues = [], compare = (base, head) => base === head ? "identical" : "ahead" } = {}) {
  const writes = [];
  const client = {
    async ensureLabel() {},
    async listOpenIssues() { return issues; },
    async getRunHistory() { return runs; },
    async getBranchHead() { return { sha }; },
    async compareCommits(base, head) { return compare(base, head); },
    async getRunJobs() { return []; },
    async createIssue({ title, body }) { writes.push(["create", title, body]); return { number: 1110 }; },
    async updateIssue(issue, { body }) { writes.push(["update", issue, body]); },
    async addComment(issue, body) { writes.push(["comment", issue, body]); },
    async closeIssue(issue) { writes.push(["close", issue]); },
  };
  return { client, writes };
}

test("Tracker opens on a proven new failure without querying an older unavailable green", async () => {
  const older = raw(3, other);
  const current = raw(4, sha, "failure");
  const { client, writes } = trackerClient([current, older]);
  const result = await runTracker(tracker, { payload: null, client, scope, reconcile: true,
    proof: { async verify(row) { assert.equal(row, current); return terminal("failure"); } },
  });
  assert.ok(result.actions.some((action) => action.type === "create"));
  assert.equal(writes[0][0], "create");
});

test("Tracker does not reopen a failure covered by legacy success", async () => {
  const problem = raw(3, other, "failure");
  const oldSuccess = raw(4);
  const { client, writes } = trackerClient([oldSuccess, problem]);
  const result = await runTracker(tracker, { payload: null, client, scope, reconcile: true,
    proof: { async verify(row) { return row === oldSuccess ? terminal("legacy-success", { legacy: true }) : terminal("failure", { legacy: true }); } },
  });
  assert.ok(result.actions.every((action) => action.type === "noop"));
  assert.deepEqual(writes, []);
});

test("Tracker can close a stored failure on a proven main success without needing old jobs", async () => {
  const problem = raw(3, other, "failure");
  const current = raw(5);
  const { client, writes } = trackerClient([current, problem], { issues: [marker(problem)] });
  const result = await runTracker(tracker, { payload: null, client, scope, reconcile: true,
    proof: { async verify(row) { assert.equal(row, current); return terminal("verified"); } },
  });
  assert.ok(result.actions.some((action) => action.type === "close-recovered"));
  assert.ok(writes.some((write) => write[0] === "close" && write[1] === 1110));
});

test("Tracker cannot close on a legacy or ambiguous success", async () => {
  for (const state of ["legacy-success", "unknown"]) {
    const problem = raw(3, other, "failure");
    const current = raw(5);
    const { client, writes } = trackerClient([current, problem], { issues: [marker(problem)] });
    await runTracker(tracker, { payload: null, client, scope, reconcile: true,
      proof: { async verify(row) { assert.equal(row, current); return terminal(state); } },
    });
    assert.ok(!writes.some((write) => write[0] === "close"), state);
  }
});

test("candidate branch event cannot touch the main failure Issue", async () => {
  const current = raw(5, sha, "success", { head_branch: "candidate" });
  const { client, writes } = trackerClient([]);
  const result = await runTracker(tracker, {
    payload: { action: "completed", workflow_run: current }, client, scope, reconcile: false,
    proof: { async verify() { assert.fail("out-of-scope event"); } },
  });
  assert.equal(result.classified.kind, "skip");
  assert.deepEqual(writes, []);
});

test("an unclassified attempt between the marker and a newer proven success prevents Close", async () => {
  const problem = raw(2, other, "failure");
  const uncertain = raw(3, other, "failure");
  const recovered = raw(4);
  const { client, writes } = trackerClient([recovered, uncertain, problem], { issues: [marker(problem)] });
  await runTracker(tracker, { payload: null, client, scope, reconcile: true,
    proof: { async verify(row) { return terminal(row === recovered ? "verified" : "unknown"); } },
  });
  assert.ok(!writes.some((write) => write[0] === "close"));
});

test("missing coverage for a legacy-only problem cannot create a new failure Issue", async () => {
  const problem = raw(3, other, "failure");
  const oldSuccess = raw(4);
  const { client, writes } = trackerClient([oldSuccess, problem], { compare() { throw new Error("older compare unavailable"); } });
  await runTracker(tracker, { payload: null, client, scope, reconcile: true,
    proof: { async verify(row) { return terminal(row === oldSuccess ? "legacy-success" : "failure", { legacy: true }); } },
  });
  assert.deepEqual(writes, []);
});

test("Tracker closes with the newest verified success without reading a long tail of older green attempts", async () => {
  const problem = raw(2, other, "failure");
  const green = Array.from({ length: 13 }, (_, i) => raw(i + 3));
  const seen = [];
  const { client, writes } = trackerClient([...green, problem], { issues: [marker(problem)] });
  await runTracker(tracker, { payload: null, client, scope, reconcile: true,
    proof: { async verify(row) { seen.push(row.id); return terminal("verified"); } },
  });
  assert.deepEqual(seen, [green.at(-1).id]);
  assert.ok(writes.some((write) => write[0] === "close" && write[1] === 1110));
});

test("Tracker does not resurrect a covered failure because an older raw-green Jobs request is unavailable", async () => {
  const problem = raw(2, other, "failure");
  const retired = raw(3, other);
  const current = raw(4);
  const seen = [];
  const { client, writes } = trackerClient([current, retired, problem]);
  await runTracker(tracker, { payload: null, client, scope, reconcile: true,
    proof: { async verify(row) {
      seen.push(row.id);
      return terminal(row === current ? "verified" : row === retired ? "unknown" : "failure");
    } },
  });
  assert.deepEqual(seen, [current.id, problem.id]);
  assert.deepEqual(writes, []);
});

test("Tracker keeps a native terminal failure summary without using Jobs from another attempt", async () => {
  for (const conclusion of ["timed_out", "startup_failure"]) {
    const failed = raw(4, sha, conclusion, { run_attempt: 2 });
    const { client, writes } = trackerClient([failed]);
    let broadCalls = 0;
    client.getRunJobs = async () => {
      broadCalls += 1;
      return [{ name: "other-attempt-jobs", conclusion: "success", run_attempt: 3 }];
    };
    const paths = [];
    const proof = proofReader(repo, async (path) => {
      paths.push(path);
      if (path.includes("/attempts/2/jobs")) {
        return { total_count: 1, jobs: [{ id: 45, run_id: failed.id, run_attempt: 3, head_sha: sha,
          name: "other-attempt-jobs", conclusion: "success", status: "completed", steps: [] }] };
      }
      assert.fail("must not read the latest attempt implicitly");
    });
    await runTracker(tracker, { payload: null, client, scope, reconcile: true, proof });
    assert.equal(broadCalls, 0);
    assert.equal(paths.length, 1);
    const created = writes.find((write) => write[0] === "create");
    assert.equal(tracker.parseMarker(created[2]).state.failure.conclusion, conclusion);
    assert.doesNotMatch(created[2], /other-attempt-jobs/);
  }
});

test("Tracker renders only verified exact-attempt Jobs for a native terminal failure", async () => {
  const failed = raw(4, sha, "timed_out", { run_attempt: 2 });
  const { client, writes } = trackerClient([failed]);
  client.getRunJobs = async () => assert.fail("the generic Jobs API is not pinned to an attempt");
  const proof = proofReader(repo, async (path) => {
    if (path.includes("/attempts/2/jobs")) {
      return { total_count: 1, jobs: [{ id: 45, run_id: failed.id, run_attempt: 2, head_sha: sha,
        name: "rt-verify", conclusion: "timed_out", status: "completed", steps: [] }] };
    }
    assert.match(path, /actions\/runs\/4$/);
    return failed;
  });
  await runTracker(tracker, { payload: null, client, scope, reconcile: true, proof });
  const created = writes.find((write) => write[0] === "create");
  assert.deepEqual(tracker.parseMarker(created[2]).state.failure.jobs, [
    { name: "rt-verify", conclusion: "timed_out" },
  ]);
});

test("Tracker still reports a real failure not covered by the verified success revision", async () => {
  const problem = raw(2, other, "failure");
  const olderGreen = raw(3, other);
  const current = raw(4);
  const { client, writes } = trackerClient([current, olderGreen, problem], {
    compare: (base, head) => base === head ? "identical" : "diverged",
  });
  await runTracker(tracker, { payload: null, client, scope, reconcile: true,
    proof: { async verify(row) { return terminal(row === current ? "verified" : "failure"); } },
  });
  const created = writes.find((write) => write[0] === "create");
  assert.equal(tracker.parseMarker(created[2]).state.failure.sha, other);
});


function historyJobs(row, generation, failing) {
  const jobs = [...(generation === "v3" ? FULL_CI_JOBS : V2_JOBS)];
  if (generation === "v1" || generation === "summary") jobs.push("evidence");
  if (generation === "summary") jobs.push("ci-summary");
  const checks = generation === "summary" ? [] : [{
    number: 2, name: generation === "v3" ? CHECKOUT_STEP : `Verify actual checkout SHA (${generation})`,
    status: "completed", conclusion: "success",
  }];
  return jobs.map((name, index) => ({
    id: row.id * 100 + index, run_id: row.id, run_attempt: row.run_attempt, head_sha: row.head_sha,
    name, status: "completed", conclusion: name === failing ? "failure" : "success", steps: checks,
  }));
}

function historicalProof(entries) {
  const byId = new Map(entries.map(([row, profile, failed]) => [row.id, { row, jobs: historyJobs(row, profile, failed) }]));
  return proofReader(repo, async (path) => {
    const match = /\/actions\/runs\/(\d+)(.*)/.exec(path);
    const entry = byId.get(Number(match?.[1]));
    if (!entry) throw new Error("retired Jobs API entry is unavailable");
    return match[2] ? { total_count: entry.jobs.length, jobs: entry.jobs } : entry.row;
  });
}

test("Daily migration certifies current 9 and prior 12 jobs, not historical 13 and 14 green runs", async () => {
  const row = raw(4);
  for (const [generation, outcome] of [["v3", "skip-verified"], ["v2", "skip-verified"], ["v1", "dry-run"], ["summary", "dry-run"]]) {
    const proof = historicalProof([[row, generation]]);
    assert.equal((await decide([row], sha, proof.verify)).outcome, outcome);
  }
});

test("Tracker migration does not file old aggregate-only red or resurrect an old covered real failure", async () => {
  const oldFailed = raw(2, other, "failure");
  const oldRecovered = raw(3);
  const retired = raw(4, sha, "failure");
  const { client, writes } = trackerClient([retired, oldRecovered, oldFailed]);
  const proof = historicalProof([[retired, "v1", "evidence"], [oldRecovered, "v1"], [oldFailed, "summary", "verify-macos"]]);
  await runTracker(tracker, { payload: null, client, scope, reconcile: true, proof });
  assert.deepEqual(proof.observations.map((event) => event.outcome), ["unverified", "legacy-success", "failure"]);
  assert.deepEqual(writes, []);
});

test("Tracker migration recovers the stored old failure using verified new 9-job proof", async () => {
  const oldFailed = raw(2, other, "failure");
  const current = raw(4);
  const { client, writes } = trackerClient([current, oldFailed], { issues: [marker(oldFailed)] });
  const proof = historicalProof([[current, "v3"]]);
  await runTracker(tracker, { payload: null, client, scope, reconcile: true, proof });
  assert.ok(writes.some((write) => write[0] === "close" && write[1] === 1110));
  assert.deepEqual(proof.observations.map((event) => event.outcome), ["verified"]);
});
