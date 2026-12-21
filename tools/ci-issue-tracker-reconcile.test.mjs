// Workflow boundary for the shared production tracker and its three triggers.
// Run: mise run test-ci-tracker-entry

import { test } from "node:test";
import { CHECKOUT_STEP, FULL_CI_JOBS, V2_JOBS, V4_CHECKOUT_STEP, V4_DEP_STEPS, V4_JOBS, V10_CHECKOUT_STEP, V10_PACKED_STEPS, V9_CHECKOUT_STEP, V9_PACKED_STEPS, V8_CHECKOUT_STEP, V8_PACKED_STEPS, V7_CHECKOUT_STEP, V7_PACKED_STEPS, V6_CHECKOUT_STEP, V6_PACKED_STEPS, V5_CHECKOUT_STEP, V5_OBSERVED_JOB, V5_PACKED_STEPS, V5_REQUIRED_JOBS } from "./full-ci-proof.mjs";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SHARED_PIN = "74c4afa35d13fb0a21bf938332543df175253df3";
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
    "scarecrow173/actions/actions/track-ci@d6d1f54d19dac43678409b2626738dc922953ee1",
    "actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02 # v4.6.2",
  ]);
  assert.doesNotMatch(tracker, /secrets\.|tools\/full-ci-entry|github\.event_path/);
  const step = tracker.split("      - name: Track Full CI failures\n")[1]?.split("      - name:")[0];
  assert.ok(step);
  assert.doesNotMatch(step, /^        (if|continue-on-error):/m);
  assert.match(step, /^          workflow-name: ci\n          issue-subject: Full CI\n          issue-label: ci-failure\n          dry-run: 'false'\n          history-policy: '\{"frontier":"proof"\}'$/m);
  const profile = JSON.parse(step.match(/^          profile: >-\n            (.+)$/m)[1]);
  assert.equal(profile.workflowFile, "ci.yml");
  assert.equal(profile.checkoutStep, CHECKOUT_STEP);
  // Shared proof starts from the job floor common to all close-authorizing layouts.
  // The selected or unmarked v3 era still requires every v3 job.
  assert.deepEqual(profile.requiredJobs, V4_JOBS);
  assert.deepEqual(profile.priorObservedCheckoutInventories, [{
    generation: "v5",
    checkoutStep: V5_CHECKOUT_STEP,
    requiredJobs: V5_REQUIRED_JOBS,
    observedJob: V5_OBSERVED_JOB,
    markers: Object.entries(V5_PACKED_STEPS).flatMap(([job, steps]) => steps.map(step => ({ job, step }))),
  }, {
    generation: "v6",
    checkoutStep: V6_CHECKOUT_STEP,
    requiredJobs: V5_REQUIRED_JOBS,
    observedJob: V5_OBSERVED_JOB,
    markers: Object.entries(V6_PACKED_STEPS).flatMap(([job, steps]) => steps.map(step => ({ job, step }))),
  }, {
    generation: "v7",
    checkoutStep: V7_CHECKOUT_STEP,
    requiredJobs: V5_REQUIRED_JOBS,
    observedJob: V5_OBSERVED_JOB,
    markers: Object.entries(V7_PACKED_STEPS).flatMap(([job, steps]) => steps.map(step => ({ job, step }))),
  }, {
    generation: "v8",
    checkoutStep: V8_CHECKOUT_STEP,
    requiredJobs: V5_REQUIRED_JOBS,
    observedJob: V5_OBSERVED_JOB,
    markers: Object.entries(V8_PACKED_STEPS).flatMap(([job, steps]) => steps.map(step => ({ job, step }))),
  }, {
    generation: "v9",
    checkoutStep: V9_CHECKOUT_STEP,
    requiredJobs: V5_REQUIRED_JOBS,
    observedJob: V5_OBSERVED_JOB,
    markers: Object.entries(V9_PACKED_STEPS).flatMap(([job, steps]) => steps.map(step => ({ job, step }))),
  }]);
  assert.deepEqual(profile.observedCheckoutInventory, {
    generation: "v10",
    checkoutStep: V10_CHECKOUT_STEP,
    requiredJobs: V5_REQUIRED_JOBS,
    observedJob: V5_OBSERVED_JOB,
    markers: Object.entries(V10_PACKED_STEPS).flatMap(([job, steps]) => steps.map(step => ({ job, step }))),
  });
  assert.match(ci, /Verify actual checkout SHA \(v10\)/, "producer and Tracker inventory must activate together");
  const [v4, current, v2, summary, evidence] = profile.generations.eras;
  assert.deepEqual([v4.id, current.id, v2.id, summary.id, evidence.id], ["v4", "current", "v2", "summary", "evidence"]);
  assert.deepEqual(v4.requiredJobs, V4_JOBS);
  assert.deepEqual(v4.markers, [
    ...V4_JOBS.map(job => ({job, step: V4_CHECKOUT_STEP})),
    ...V4_DEP_STEPS.map(step => ({job: "verify (ubuntu-latest)", step})),
  ]);
  assert.deepEqual(v4.anyOf, [{ allOf: ["v4"] }]);
  assert.equal(profile.generations.unmarked, "current");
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

const PR_FAST_CHECK_FILE = "pr-fast-check.yml";

test("only the isolated fast check may have ordinary PR triggers", () => {
  assert.ok(workflowFiles.includes(PR_FAST_CHECK_FILE));
  for (const file of workflowFiles) {
    const on = onBlock(wf(file));
    if (file === PR_FAST_CHECK_FILE) {
      assert.equal(on.trimEnd(), [
        "  pull_request:",
        "    branches: [main]",
        "    types: [opened, reopened, synchronize, ready_for_review]",
      ].join("\n"));
    }
    for (const banned of [/pull_request_target/, /merge_group/, /^\s+push:/m, ...(file === PR_FAST_CHECK_FILE ? [] : [/pull_request/])]) {
      assert.doesNotMatch(on, banned, file + " must not carry " + banned);
    }
  }
});

test("single trusted PR job uses pinned dependencies, no secret/cache writes and scope-aware verification", () => {
  const fast = wf(PR_FAST_CHECK_FILE);
  assert.match(fast, /^name: PR Fast Check$/m);
  assert.deepEqual([...fast.matchAll(/^[ \t]*permissions:[ \t]*([^\n]*)\n((?:[ \t]+[\w-]+:[^\n]*\n)*)/gm)].map(m => [m[1], m[2]]),
    [["", "  contents: read\n"]]);
  assert.doesNotMatch(fast, /\bsecrets\s*(?:\.|\[)|deploy_key|(?:key|token):\s*\$\{\{|\btrack-ci\b|rust-cache|\bmold\b|continue-on-error/);
  assert.match(fast, /^  group: pr-fast-check-\$\{\{ github\.event\.pull_request\.number \}\}\n  cancel-in-progress: true$/m);
  const jobs = fast.split("\njobs:\n")[1];
  assert.deepEqual([...jobs.matchAll(/^  ([\w-]+):$/gm)].map(m => m[1]), ["pr-fast-check"]);
  assert.match(jobs, /^    if: >-\n      vars\.PR_FAST_CHECK_DISABLED != '1' &&\n      !github\.event\.pull_request\.draft &&\n      github\.event\.pull_request\.head\.repo\.full_name == github\.repository$/m);
  assert.match(jobs, /^    runs-on: ubuntu-latest\n    timeout-minutes: 25$/m);
  const pinnedActions = [...fast.matchAll(/^        uses: ([^@]+)@([0-9a-f]{40})(?: #.*)?$/gm)].map(m => m[1]);
  assert.deepEqual(pinnedActions, [
    "actions/checkout", "scarecrow173/actions/actions/verify-checkout", "scarecrow173/actions/actions/pr-precheck",
    "scarecrow173/actions/actions/setup-ci-toolchain", "scarecrow173/actions/actions/ruviform-dep-access",
    "scarecrow173/actions/actions/setup-gpui-linux-deps", "scarecrow173/actions/actions/compiler-cache",
  ]);
  assert.equal([...fast.matchAll(/^[ \t]+uses:/gm)].length, pinnedActions.length);
  assert.match(fast, /^        uses: scarecrow173\/actions\/actions\/pr-precheck@d6d1f54d19dac43678409b2626738dc922953ee1$/m);
  assert.match(fast, /^        uses: scarecrow173\/actions\/actions\/ruviform-dep-access@d6d1f54d19dac43678409b2626738dc922953ee1$/m);
  // An adaptive precheck can safely fall all the way back after reading actual
  // Cargo metadata. The resulting Full scope must still run these contracts.
  assert.match(fast, /Resolve impacted workspace members[\s\S]+Check workflow and checkout proof contracts\n        if: steps\.precheck\.outputs\.skip != 'true' && steps\.scope\.outputs\.mode == 'full'\n        run: mise run test-ci-inputs/);

  assert.match(fast, /^          ref: \$\{\{ github\.sha \}\}\n          fetch-depth: 0\n          persist-credentials: false\n          lfs: false$/m);
  const checkoutProof = fast.split("\n      - name: Verify actual tested checkout\n")[1].split("\n      - name: ")[0];
  assert.doesNotMatch(fast, /merge_group|mq-full|test-app-gpui/);
  assert.match(checkoutProof, /^          event-sha: \$\{\{ github\.sha \}\}$/m);
  assert.doesNotMatch(checkoutProof, /expected-sha|expected-required/);
  assert.match(fast, /^          cache_save: 'false'$/m);
  assert.match(fast, /^          mise_version: '2026\.12\.13'$/m);
  assert.match(fast, /^          tools: .*'rust node cargo-nextest' \|\| 'rust node sccache cargo-nextest'/m);
  assert.match(fast, /^          profile: build$/m);
  const steps = fast.split(/^      - name: /m);
  const pre = steps.findIndex(step => step.startsWith("Classify impact"));
  const doc = steps.findIndex(step => step.startsWith("Check documentation structure"));
  const setup = steps.findIndex(step => step.startsWith("Set up locked CI tools"));
  assert.ok(pre > 0 && pre < doc && doc < setup);
  assert.match(steps[doc], /if: steps\.precheck\.outputs\.skip == 'true'/);
  const scope = steps.find(step => step.startsWith("Resolve impacted workspace members"));
  assert.match(scope, /CHANGED_FILES: \$\{\{ steps\.precheck\.outputs\.changed_files \}\}/);
  assert.match(scope, /run: node tools\/ci\/pr-scope\.mjs/);
  const dep = steps.findIndex(step => step.startsWith("Verify public Ruviform dependency contract\n"));
  assert.equal(steps[dep].trimEnd(), [
    "Verify public Ruviform dependency contract",
    "        if: steps.precheck.outputs.skip != 'true'",
    "        uses: scarecrow173/actions/actions/ruviform-dep-access@d6d1f54d19dac43678409b2626738dc922953ee1",
    "        with:",
    "          verify_lockfile: 'true'",
  ].join("\n"), "a key or any extra input must not reach a PR dependency probe");
  const fetch = steps.findIndex(step => step.startsWith("Fetch the public locked dependency graph"));
  assert.ok(dep < fetch && fetch < steps.length - 1);
  const broker = steps.find(step => step.startsWith("Start compiler cache"));
  assert.match(broker, /if: steps\.precheck\.outputs\.skip != 'true' && vars\.CI_SCCACHE_DISABLE != '1'/);
  assert.match(broker, /^          namespace: synvelis-v1-Linux\n          mode: read-only$/m);
  for (const expensive of steps.slice(setup)) assert.match(expensive, /if: steps\.precheck\.outputs\.skip != 'true'/);
  assert.match(steps[fetch], /^        run: cargo fetch --locked --target x86_64-unknown-linux-gnu$/m);
  assert.doesNotMatch(fast, /CARGO_NET_OFFLINE/);
  assert.doesNotMatch(steps.slice(0, -1).join("\n"), /\.cargo\/config|offline\s*=\s*true/);
  assert.deepEqual(steps.at(-1).trimEnd().split("        run: |\n").at(1), [
    "          mkdir .cargo",
    "          trap 'rm -f .cargo/config.toml; rmdir .cargo' EXIT",
    "          printf '[net]\\noffline = true\\n' > .cargo/config.toml",
    "          mise run verify-pr-fast",
  ].join("\n"));
  assert.match(fast, /^          VERIFY_MODE: \$\{\{ steps\.scope\.outputs\.mode \}\}$/m);
  assert.match(fast, /^          PR_PACKAGES: \$\{\{ steps\.scope\.outputs\.packages \}\}$/m);
  assert.match(readFileSync(join(ROOT,"mise.toml"),"utf8"), /run = "node tools\/ci\/verify-pr-fast\.mjs"/);
});

test("packed ci.yml keeps every required step and exact checkout, with a single independent observer", () => {
  const jobs = ["verify", "verify-macos", "gw10-verify", "msrv-verify"];
  const jobsBlock = ci.split(/^jobs:$/m)[1];
  assert.deepEqual([...jobsBlock.matchAll(/^  ([\w-]+):(?=[ \t]|$)/gm)].map((m) => m[1]), jobs);
  const matrixJobs = new Set(["verify", "gw10-verify"]);
  const guardAction = "scarecrow173/actions/actions/verify-checkout@d6d1f54d19dac43678409b2626738dc922953ee1";
  for (const id of jobs) {
    const part = jobsBlock.split("\n  " + id + ":\n")[1].split(/\n  [\w-]+:\n/)[0];
    const [job, steps] = part.split(/^    steps:$/m);
    assert.doesNotMatch(job, /^    needs:/m, id);
    if (matrixJobs.has(id)) {
      assert.match(job, /^    runs-on: \$\{\{ matrix\.os \}\}$/m, id);
      assert.match(job, /^        os: \[ubuntu-latest, windows-latest\]$/m, id);
      assert.doesNotMatch(job, /^        (?:include|exclude):/m, id);
    }
    if (id === "verify-macos") {
      assert.match(job, /^    if: vars\.CI_MACOS_DISABLED != '1'$/m, id);
      assert.match(job, /^    runs-on: macos-latest$/m, id);
      assert.match(job, /^    continue-on-error: true$/m, id);
      assert.match(job, /^    timeout-minutes: 60$/m, id);
    } else assert.doesNotMatch(job, /^    (?:if|continue-on-error):/m, id);
    const [checkout, guard] = steps.split(/^      - /m).slice(1, 3);
    assert.match(checkout, /^name: Checkout repository\n/, id);
    assert.match(checkout, /^        uses: actions\/checkout@[a-f0-9]{40}(?: # .+)?$/m, id);
    assert.match(checkout, /^          ref: \$\{\{ github\.sha \}\}$/m, id);
    assert.match(checkout, /^          persist-credentials: false$/m, id);
    if (id === "verify") assert.match(checkout, /^          fetch-depth: 0\b/m, id);
    else assert.doesNotMatch(checkout, /^          fetch-depth:/m, id);
    assert.doesNotMatch(checkout, /inputs\.expected_sha|^        (?:if|continue-on-error):/m, id);
    assert.deepEqual(guard?.split("\n").filter((line) => line.trim() && !line.trimStart().startsWith("#")).sort(), [
      "name: " + V10_CHECKOUT_STEP,
      "        id: checkout-proof",
      "        uses: " + guardAction,
      "        with:",
      "          expected-sha: ${{ inputs.expected_sha }}",
      "          expected-case-insensitive: 'true'",
    ].sort(), id);
    for (const [name, required] of Object.entries(V10_PACKED_STEPS)) {
      if (name.replace(/ \(.*$/, "") !== id) continue;
      for (const gate of required) {
        const matching = steps.split(/^      - name: /m).filter(s => s.startsWith(gate + "\n"));
        assert.equal(matching.length, 1, name + ": " + gate);
        assert.doesNotMatch(matching[0], /^        continue-on-error:/m);
        if (name.includes("windows")) assert.doesNotMatch(matching[0], /^        if: (?:runner\.os == 'Linux'|matrix\.os == 'ubuntu-latest')/m);
      }
    }
  }
  assert.match(ci.split("\n  verify-macos:")[0], /mise run test-ci-inputs/);
  assert.doesNotMatch(ci, /tools\/ci-evidence\.mjs|mise run (?:ci-evidence-gate|test-ci-evidence)/);
});

test("daily still validates and invokes its local Full CI adapter", () => {
  assert.match(daily, /node tools\/full-ci-entry\.mjs daily --report daily-ci-report\.json/);
  assert.match(daily, /node --test tools\/full-ci-entry\.test\.mjs/);
  const toolchain = daily.slice(daily.indexOf("- name: Set up the locked Node dispatcher"), daily.indexOf("- name: Checkout shared CI implementation"));
  assert.match(toolchain, /uses: scarecrow173\/actions\/actions\/setup-ci-toolchain@d6d1f54d19dac43678409b2626738dc922953ee1/);
  assert.match(toolchain, /^          tools: node$/m);
  assert.match(toolchain, /^          mise_version: '2026\.12\.13'$/m);
  assert.match(toolchain, /^          cache_save: 'false'$/m);
  assert.match(toolchain, /^          restore_cargo_cache: 'false'$/m);
  assert.doesNotMatch(toolchain, /github_token|persist_github_token|deploy_key/);
});

test("mise task entry point exists", () => {
  const mise = readFileSync(join(ROOT, "mise.toml"), "utf8")
    .replaceAll("\r\n", "\n");
  const ciInputs = mise.match(
    /^\[tasks\.test-ci-inputs\]\n([\s\S]*?)(?=^\[tasks\.)/m,
  );
  assert.ok(ciInputs, "mise.toml must define tasks.test-ci-inputs");
  // Block-scoped match: the bash --test-tmp prelude legitimately contains
  // `[` characters (array expansions), so a [^[]* shape match is wrong.
  assert.match(ciInputs[1], /tools\/ci-lane-policy\.test\.mjs/);
  assert.match(
    mise,
    /\[tasks\.test-ci-tracker-entry\]/,
    "mise.toml must define tasks.test-ci-tracker-entry",
  );
});
