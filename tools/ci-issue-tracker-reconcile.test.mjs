// Workflow boundary for the shared production tracker and its three triggers.
// Run: mise run test-ci-tracker-entry

import { test } from "node:test";
import { CHECKOUT_STEP, FULL_CI_JOBS, V2_JOBS } from "./full-ci-proof.mjs";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SHARED_PIN = "eed590e0a3837e61c943d9de1d3efcfd7df32cb0";
const OLD_PIN = "73d51d875e2876a75fb2077c471ea8d04478c082";
const SHARED_PATH = ".ci-shared/ruviform";
const CONCURRENCY_GROUP = "ci-issue-tracker-${{ github.repository }}";

function wf(name) {
  // Normalize CRLF so structural regexes do not depend on checkout EOL.
  return readFileSync(join(ROOT, ".github", "workflows", name), "utf8")
    .replaceAll("\r\n", "\n");
}

// Extract the `on:` block up to the next top-level key (a non-indented,
// non-comment line). Keeps assertions scoped to the trigger section.
function onBlock(text) {
  const m = text.match(/^on:\n((?:[ \t].*\n|#.*\n|\s*\n)*)/m);
  assert.ok(m, "workflow must contain an `on:` block");
  return m[1];
}

// Extract the shared `scarecrow173/ruviform` checkout `with:` mapping for
// pin assertions. Bounded by the indentation of the `repository:` key —
// sibling keys share that indent; a shallower line ends the mapping.
function sharedCheckoutBlock(text) {
  const m = text.match(
    /^(\s+)repository:\s*scarecrow173\/ruviform\n((?:\1\S[^\n]*\n)+)/m,
  );
  assert.ok(m, "must check out scarecrow173/ruviform");
  return m[2];
}

const daily = wf("daily-ci.yml");
const tracker = wf("ci-issue-tracker.yml");
const ci = wf("ci.yml");
const workflowFiles = readdirSync(join(ROOT, ".github", "workflows")).filter(
  (f) => /\.ya?ml$/.test(f),
);

test("daily retains its pinned Ruviform checkout and credential boundary", () => {
  const block = sharedCheckoutBlock(daily);
  assert.ok(block.includes("ref: " + SHARED_PIN));
  assert.ok(block.includes("path: " + SHARED_PATH));
  assert.match(block, /ssh-key:\s*\$\{\{\s*secrets\.CROSS_REPO_DEPLOY_KEY\s*\}\}/);
  assert.match(block, /persist-credentials:\s*false/);
});

test("shared pin: old 73d51d8 pin is gone from every workflow", () => {
  assert.ok(workflowFiles.length > 0, "workflow directory must be non-empty");
  for (const name of workflowFiles) {
    assert.ok(
      !wf(name).includes(OLD_PIN),
      `${name} must not retain the old shared pin`,
    );
  }
});

test("one tracker: exact completion, schedule and manual triggers", () => {
  assert.equal(onBlock(tracker).trimEnd(), [
    "  workflow_run:",
    "    workflows: [ci]",
    "    types: [completed]",
    "    branches: [main]",
    "  schedule:",
    '    - cron: "47 */6 * * *"',
    "  workflow_dispatch:",
  ].join("\n"));
  assert.ok(!workflowFiles.includes("ci-issue-tracker-reconcile.yml"));
});

test("one tracker: exact writer job, shared concurrency, and dispatch guard", () => {
  assert.ok(tracker.includes("concurrency:\n  group: " + CONCURRENCY_GROUP +
    "\n  cancel-in-progress: false\n"));
  const jobs = tracker.split("\njobs:\n")[1] ?? "";
  assert.deepEqual([...jobs.matchAll(/^  ([\w-]+):/gm)].map(m => m[1]), ["track"]);
  const guard = jobs.match(/    if: >-\n([\s\S]+?)\n    runs-on: ubuntu-latest\n    timeout-minutes: 15\n/);
  assert.ok(guard, "track job must gate each trigger before it gets write permissions");
  assert.equal(guard[1].trim().replace(/\s+/g, " "),
    "(github.event_name == 'workflow_run' && github.event.workflow_run.name == 'ci' && github.event.workflow_run.head_branch == 'main') || github.event_name == 'schedule' || (github.event_name == 'workflow_dispatch' && github.ref == format('refs/heads/{0}', github.event.repository.default_branch))");
});

test("one shared action owns all writes and consumes trusted configuration", () => {
  assert.match(tracker, /^permissions: \{\}$/m);
  assert.match(tracker, /^    permissions:\n      contents: read\n      actions: read\n      issues: write\n    steps:/m);
  assert.deepEqual([...tracker.matchAll(/^        uses: (.+)$/gm)].map(m => m[1]), [
    "scarecrow173/actions/actions/track-ci@a4095aaad315b56347d6843be5e82d00d9d62a8f",
    "actions/upload-artifact@v4",
  ]);
  assert.doesNotMatch(tracker, /secrets\.|tools\/full-ci-entry|github\.event_path/);
  const step = tracker.split("      - name: Track Full CI failures\n")[1]?.split("      - name:")[0];
  assert.ok(step);
  assert.doesNotMatch(step, /^        (if|continue-on-error):/m);
  assert.match(step, /^          workflow-name: ci\n          issue-subject: Full CI\n          issue-label: ci-failure\n          dry-run: 'false'\n          history-policy: '\{"frontier":"proof"\}'$/m);
  const profile = JSON.parse(step.match(/^          profile: >-\n            (.+)$/m)[1]);
  assert.equal(profile.workflowFile, "ci.yml");
  assert.equal(profile.checkoutStep, CHECKOUT_STEP);
  assert.deepEqual(profile.requiredJobs, FULL_CI_JOBS);
  const [current, v2, summary, evidence] = profile.generations.eras;
  assert.deepEqual([current.id, v2.id, summary.id, evidence.id], ["current", "v2", "summary", "evidence"]);
  assert.deepEqual(current.requiredJobs, FULL_CI_JOBS);
  assert.deepEqual(v2.requiredJobs, V2_JOBS);
  assert.deepEqual(v2.markers, V2_JOBS.map(job => ({job, step: "Verify actual checkout SHA (v2)"})));
  assert.deepEqual(current.markers, FULL_CI_JOBS.map(job => ({job, step: CHECKOUT_STEP})));
  assert.equal(current.coverOnly ?? false, false);
  assert.equal(summary.coverOnly, true);
  assert.equal(evidence.coverOnly, true);
});

test("one tracker: preserve both artifact names and shared report bytes", () => {
  assert.ok(tracker.includes("REPORT_PATH: ${{ steps.shared-tracker.outputs.report-path }}"));
  assert.ok(tracker.includes('cp -- "$REPORT_PATH" ci-issue-tracker-report.json'));
  assert.ok(tracker.includes("name: ${{ github.event_name == 'workflow_run' && 'ci-issue-tracker' || 'ci-issue-tracker-reconcile' }}-report-attempt-${{ github.run_attempt }}"));
  assert.match(tracker, /^          path: ci-issue-tracker-report\.json\n          if-no-files-found: error$/m);
});

test("daily entry unchanged: no tracker responsibilities mixed in", () => {
  assert.doesNotMatch(daily, /tracker\.mjs/);
  assert.doesNotMatch(daily, /--reconcile/);
});

test("ci.yml is workflow_dispatch-only (Issue #145 trigger removal)", () => {
  const on = onBlock(ci);
  assert.match(on, /workflow_dispatch:/);
  for (const banned of [
    /pull_request/,
    /pull_request_target/,
    /^\s+push:/m,
    /schedule:/,
    /workflow_run/,
  ]) {
    assert.doesNotMatch(
      on,
      banned,
      `ci.yml must not carry trigger matching ${banned}`,
    );
  }
  // The expected_sha input is the receive-side of daily-ci's dispatch
  // contract — it must survive trigger removal.
  assert.match(on, /expected_sha:/);
  assert.match(on, /required:\s*false/);
});

// One exact-file exception, for the temporary owner-only draft PR trial.
// The normal workflow deny-list still applies to every other file.
const TRIAL_WORKFLOW = "synvelis-pr-gate-pr-trial.yml";
const TRIAL_TRIGGER = [
  "  pull_request:",
  "    types: [opened]",
  "    branches: [main]",
  "    paths:",
  "      - crates/synvelis-app/src/bin/synvelis-native.rs"
].join("\n");
const TRIAL_GUARD = [
  "github.event_name == 'pull_request'",
  "github.event.action == 'opened'",
  "github.repository == 'scarecrow173/synvelis'",
  "github.event.pull_request.base.repo.full_name == 'scarecrow173/synvelis'",
  "github.event.pull_request.head.repo.full_name == 'scarecrow173/synvelis'",
  "github.event.pull_request.base.ref == 'main'",
  "github.event.pull_request.head.ref == 'dot/synvelis-pr-gate-live-trial-20261221'",
  "github.event.pull_request.head.sha == 'c152ffd1d9b049964bef77b69070eab956dad8e8'",
  "github.event.pull_request.draft == true",
  "github.event.pull_request.user.login == 'scarecrow173'",
  "github.actor == 'scarecrow173'",
  "github.triggering_actor == 'scarecrow173'",
  "github.ref == format('refs/pull/{0}/merge', github.event.pull_request.number)",
  "github.run_attempt == '1'"
].join(" && ");

function assertWorkflowTriggerBoundary(name, text) {
  const on = onBlock(text);
  if (name !== TRIAL_WORKFLOW) {
    assert.doesNotMatch(on, /\b(?:pull_request|pull_request_target|push)\b/,
      `${name} must not carry PR or push triggers`);
    return;
  }
  assert.equal(on.trimEnd(), TRIAL_TRIGGER, "temporary pilot trigger broadened");
  assert.match(text, /^permissions:\n  contents: read\n/m);
  assert.equal([...text.matchAll(/^\s*permissions:/gm)].length, 1);
  assert.doesNotMatch(text, /\bsecrets\s*(?:\.|\[)/);
  const jobs = text.split("\njobs:\n")[1] ?? "";
  assert.deepEqual([...jobs.matchAll(/^  ([\w-]+):/gm)].map(m => m[1]), ["trial"]);
  const guard = jobs.match(/^    if: >-\n((?:      [^\n]+\n)+)/m);
  assert.ok(guard, "temporary pilot must be fenced before any step runs");
  assert.equal(guard[1].trim().replace(/\s+/g, " "), TRIAL_GUARD);
}

test("no workflow retains PR/push triggers except the one exact temporary pilot", () => {
  for (const name of workflowFiles) {
    assertWorkflowTriggerBoundary(name, wf(name));
  }
});

test("temporary PR pilot exception rejects trigger, path, fork, actor and access widening", () => {
  if (!workflowFiles.includes(TRIAL_WORKFLOW)) return;
  const pilot = wf(TRIAL_WORKFLOW);
  for (const [before, after] of [
    ["  pull_request:", "  pull_request_target:"],
    ["    types: [opened]", "    types: [opened, synchronize]"],
    ["    branches: [main]", "    branches: [main, other]"],
    ["    paths:", "  push:\n    branches: [main]\n    paths:"],
    ["      - crates/synvelis-app/src/bin/synvelis-native.rs", '      - "**"'],
    ["github.event.pull_request.head.repo.full_name == 'scarecrow173/synvelis'", "github.event.pull_request.head.repo.full_name != ''"],
    ["github.event.pull_request.head.ref == 'dot/synvelis-pr-gate-live-trial-20261221'", "github.event.pull_request.head.ref != ''"],
    ["github.event.pull_request.head.sha == 'c152ffd1d9b049964bef77b69070eab956dad8e8'", "github.event.pull_request.head.sha != ''"],
    ["github.event.pull_request.draft == true", "github.event.pull_request.draft != null"],
    ["github.triggering_actor == 'scarecrow173'", "github.triggering_actor != ''"],
    ["github.run_attempt == '1'", "github.run_attempt != ''"],
    ["  contents: read", "  contents: write"],
    ['  GIT_TERMINAL_PROMPT: "0"', "  UNEXPECTED: ${{ secrets['DEPLOY_KEY'] }}"],
  ]) {
    assert.ok(pilot.includes(before), `missing mutation surface: ${before}`);
    assert.throws(() => assertWorkflowTriggerBoundary(TRIAL_WORKFLOW, pilot.replace(before, after)));
  }
  assert.throws(() => assertWorkflowTriggerBoundary("other.yml", pilot));
  assert.throws(() => assertWorkflowTriggerBoundary("other.yml", "on:\n  'push':\n    branches: [main]\n"));
});

test("ci.yml keeps every actual job without aggregators; each checkout is verified before later steps", () => {
  const jobs = ["verify", "verify-macos", "rt-verify", "gw10-verify", "gw10-verify-macos",
    "msrv-verify", "dep-guard"];
  // Bounded to jobs/steps: a comment, later step, or the same guard in another job is not proof.
  const jobsBlock = ci.split(/^jobs:$/m)[1];
  assert.deepEqual([...jobsBlock.matchAll(/^  ([\w-]+):(?=[ \t]|$)/gm)].map((m) => m[1]), jobs);
  const matrixJobs = new Set(["verify", "gw10-verify"]);
  const guardAction = "scarecrow173/actions/actions/verify-checkout@5ba588fb775872704349a9bc9fa64fa353f0e487";
  for (const id of jobs) {
    const part = jobsBlock.split("\n  " + id + ":\n")[1].split(/\n  [\w-]+:\n/)[0];
    const [job, steps] = part.split(/^    steps:$/m);
    assert.doesNotMatch(job, /^    (?:if|continue-on-error):/m, id);
    if (matrixJobs.has(id)) {
      assert.match(job, /^    runs-on: \$\{\{ matrix\.os \}\}$/m, id);
      assert.match(job, /^        os: \[ubuntu-latest, windows-latest\]$/m, id);
      assert.doesNotMatch(job, /^        (?:include|exclude):/m, id);
    } else {
      const runner = id.endsWith("-macos") ? "macos-latest" : "ubuntu-latest";
      assert.ok(job.split("\n").includes("    runs-on: " + runner), id);
    }
    const [checkout, guard] = steps.split(/^      - /m).slice(1, 3);
    assert.match(checkout, /^name: Checkout repository\n/, id);
    assert.match(checkout, /^        uses: actions\/checkout@\S+$/m, id);
    assert.match(checkout, /^          ref: \$\{\{ github\.sha \}\}$/m, id);
    assert.doesNotMatch(checkout, /inputs\.expected_sha|^        (?:if|continue-on-error):/m, id);
    // The pinned action defaults event-sha to github.sha, expected-required to false,
    // and working-directory to github.workspace. No override or skip is allowed.
    assert.deepEqual(guard?.split("\n").filter((line) => line.trim() && !line.trimStart().startsWith("#")).sort(), [
      "name: Verify actual checkout SHA (v3)",
      "        id: checkout-proof",
      "        uses: " + guardAction,
      "        with:",
      "          expected-sha: ${{ inputs.expected_sha }}",
      "          expected-case-insensitive: 'true'",
    ].sort(), id);
  }
  const dep = ci.split("\n  dep-guard:\n")[1];
  assert.match(dep, /ruviform_sha: \$\{\{ steps\.lockguard\.outputs\.ruviform_sha \}\}/);
  assert.match(dep, /ruviform resolved SHA: \$\{\{ steps\.lockguard\.outputs\.ruviform_sha/);
  assert.match(dep, /commit: \$\(git rev-parse HEAD/);
  assert.match(dep, /workflow revision: %s/);
  assert.match(dep, /expected SHA: %s/);
  assert.match(ci.split("\n  verify-macos:")[0], /mise run test-ci-inputs/);
  assert.doesNotMatch(ci, /tools\/ci-evidence\.mjs|mise run (?:ci-evidence-gate|test-ci-evidence)/);
});

test("daily still validates and invokes its local Full CI adapter", () => {
  assert.match(daily, /node tools\/full-ci-entry\.mjs daily --report daily-ci-report\.json/);
  assert.match(daily, /node --test tools\/full-ci-entry\.test\.mjs/);
});

test("mise task entry point exists", () => {
  const mise = readFileSync(join(ROOT, "mise.toml"), "utf8")
    .replaceAll("\r\n", "\n");
  assert.match(mise, /^\[tasks\.test-ci-inputs\][^\[]*tools\/ci-lane-policy\.test\.mjs/m);
  assert.match(
    mise,
    /\[tasks\.test-ci-tracker-entry\]/,
    "mise.toml must define tasks.test-ci-tracker-entry",
  );
});
