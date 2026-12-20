// Consumer-side contract test for the issue tracker and its reconcile mode.
// Pins the workflow-level contract (shared pin / mode separation / guard /
// entry triggers / unchanged daily + ci triggers) as structural
// text assertions — no YAML parser dependency. The shared evaluator's own
// judgement contract lives in Ruviform's ci/tracker tests (91 mock tests);
// this suite only asserts that Synvelis invokes that implementation
// correctly.
//
// Run: mise run test-ci-tracker-entry

import { test } from "node:test";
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

test("shared pin: both workflows pin ruviform checkout to eed590e", () => {
  for (const [name, text] of [
    ["daily-ci.yml", daily],
    ["ci-issue-tracker.yml", tracker],
  ]) {
    const block = sharedCheckoutBlock(text);
    assert.match(
      block,
      new RegExp(`ref:\\s*${SHARED_PIN}`),
      `${name} must pin shared checkout to ${SHARED_PIN}`,
    );
    assert.match(
      block,
      new RegExp(`path:\\s*${SHARED_PATH.replaceAll("/", "\\/")}`),
      `${name} must check shared impl out to ${SHARED_PATH}`,
    );
    assert.match(
      block,
      /ssh-key:\s*\$\{\{\s*secrets\.CROSS_REPO_DEPLOY_KEY\s*\}\}/,
      `${name} must reuse CROSS_REPO_DEPLOY_KEY (no new secrets)`,
    );
    assert.match(
      block,
      /persist-credentials:\s*false/,
      `${name} shared checkout must not persist credentials`,
    );
  }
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
  assert.deepEqual([...jobs.matchAll(/^  ([\w-]+):/gm)].map((m) => m[1]), ["track", "shared-read-only"]);
  const [writer, shadow] = jobs.split("\n  shared-read-only:\n");
  assert.match(writer, /^    permissions:\n      contents: read\n      actions: read\n      issues: write\n    steps:/m);
  assert.match(shadow, /^    permissions:\n      actions: read\n      issues: read\n    steps:/m);
  assert.match(shadow, /^        uses: scarecrow173\/actions\/actions\/track-ci@[0-9a-f]{40}$/m);
  assert.match(shadow, /^          dry-run: 'true'$/m);
  assert.doesNotMatch(shadow, /secrets\./);
  const guard = jobs.match(/    if: >-\n([\s\S]+?)\n    runs-on: ubuntu-latest\n    timeout-minutes: 15\n/);
  assert.ok(guard, "track job must gate each trigger before it gets write permissions");
  assert.equal(guard[1].trim().replace(/\s+/g, " "),
    "(github.event_name == 'workflow_run' && github.event.workflow_run.name == 'ci' && github.event.workflow_run.head_branch == 'main') || github.event_name == 'schedule' || (github.event_name == 'workflow_dispatch' && github.ref == format('refs/heads/{0}', github.event.repository.default_branch))");
});

test("one tracker: exact write-job permissions and trusted checkout", () => {
  assert.match(tracker, /^permissions: \{\}$/m);
  assert.match(tracker, /^    permissions:\n      contents: read\n      actions: read\n      issues: write\n    steps:/m);
  assert.doesNotMatch(tracker, /secrets\.(?!GITHUB_TOKEN\b|CROSS_REPO_DEPLOY_KEY\b)[A-Z_]+/);
  const own = tracker.match(/- name: Checkout trusted default-branch repository\n([\s\S]+?)\n      - name:/);
  assert.ok(own, "tracker must check out trusted default-branch code");
  assert.match(own[1], /ref: \$\{\{ github\.event_name == 'workflow_run' && github\.sha \|\| github\.event\.repository\.default_branch \|\| 'main' \}\}/);
  assert.match(own[1], /persist-credentials: false/);
});

test("one tracker: mutually exclusive modes, exact arguments and secrets", () => {
  const eventStep = tracker.match(/- name: Evaluate completed run and update failure issue\n([\s\S]+?)\n\n      - name:/);
  const reconcileStep = tracker.match(/- name: Reconcile authoritative run history and update failure issue\n([\s\S]+?)\n\n      - name:/);
  assert.equal(eventStep?.[1], [
    "        if: github.event_name == 'workflow_run'",
    "        env:",
    "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}",
    "          TRACKER_EVENT_PATH: ${{ github.event_path }}",
    "        run: mise exec -- node tools/full-ci-entry.mjs tracker --report ci-issue-tracker-report.json",
  ].join("\n"));
  assert.equal(reconcileStep?.[1], [
    "        if: github.event_name == 'schedule' || github.event_name == 'workflow_dispatch'",
    "        env:",
    "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}",
    "        run: mise exec -- node tools/full-ci-entry.mjs tracker --reconcile --report ci-issue-tracker-report.json",
  ].join("\n"));
  assert.equal((tracker.match(/tools\/full-ci-entry\.mjs tracker /g) ?? []).length, 2);
  assert.equal((tracker.match(/TRACKER_EVENT_PATH:/g) ?? []).length, 1);
});

test("one tracker: self-test both evaluators before either issue-writing step", () => {
  const run = tracker.indexOf("run: mise exec -- node tools/full-ci-entry.mjs tracker");
  for (const testStep of [
    "run: mise exec -- node --test .ci-shared/ruviform/ci/tracker/",
    "run: mise exec -- node --test tools/full-ci-entry.test.mjs",
  ]) {
    const selfTest = tracker.indexOf(testStep);
    assert.ok(selfTest !== -1 && selfTest < run);
  }
  assert.match(tracker, /git -C \.ci-shared\/ruviform rev-parse HEAD/);
});

test("one tracker: distinguish event and reconcile report artifacts", () => {
  assert.match(tracker, /if: always\(\)\n\s+uses: actions\/upload-artifact@v4\n/);
  assert.match(tracker, /name: \$\{\{ github\.event_name == 'workflow_run' && 'ci-issue-tracker' \|\| 'ci-issue-tracker-reconcile' \}\}-report-attempt-\$\{\{ github\.run_attempt \}\}/);
  assert.match(tracker, /path: ci-issue-tracker-report\.json/);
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

test("no workflow retains PR/push triggers (negative scan)", () => {
  for (const name of workflowFiles) {
    const on = onBlock(wf(name));
    for (const banned of [/pull_request/, /pull_request_target/, /^\s+push:/m]) {
      assert.doesNotMatch(
        on,
        banned,
        `${name} must not carry trigger matching ${banned}`,
      );
    }
  }
});

test("ci.yml keeps every actual job without aggregators; each checkout is verified before later steps", () => {
  const jobs = ["verify", "verify-macos", "rt-verify", "gw10-verify", "gw10-verify-macos",
    "msrv-verify", "ui-verify", "ui-verify-macos", "dep-guard"];
  // Bounded to jobs/steps: a comment, later step, or the same guard in another job is not proof.
  const jobsBlock = ci.split(/^jobs:$/m)[1];
  assert.deepEqual([...jobsBlock.matchAll(/^  ([\w-]+):(?=[ \t]|$)/gm)].map((m) => m[1]), jobs);
  const matrixJobs = new Set(["verify", "gw10-verify", "ui-verify"]);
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
      "name: Verify actual checkout SHA (v2)",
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

test("all three management modes invoke the proven CI adapter", () => {
  assert.match(daily, /node tools\/full-ci-entry\.mjs daily --report daily-ci-report\.json/);
  assert.match(tracker, /node tools\/full-ci-entry\.mjs tracker --report ci-issue-tracker-report\.json/);
  assert.match(tracker, /node tools\/full-ci-entry\.mjs tracker --reconcile --report/);
  for (const workflow of [daily, tracker]) {
    assert.match(workflow, /node --test tools\/full-ci-entry\.test\.mjs/);
  }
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
