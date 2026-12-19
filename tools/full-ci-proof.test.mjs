import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { assessFullCiRun, CHECKOUT_STEP, FULL_CI_JOBS, readFullCiAttempt } from "./full-ci-proof.mjs";

const sha = "a".repeat(40);
const other = "b".repeat(40);
const repo = "scarecrow173/synvelis";
const run = { id: 42, attempt: 1, sha, branch: "main", conclusion: "success" };
const step = { name: CHECKOUT_STEP, status: "completed", conclusion: "success", number: 2 };
const rows = (attempt = 1) => FULL_CI_JOBS.map((name, i) => ({
  id: 100 * attempt + i, run_id: run.id, run_attempt: attempt, head_sha: sha,
  name, status: "completed", conclusion: "success", steps: [step],
}));
const altered = (name, update) => rows().map((row) => row.name === name ? { ...row, ...update } : row);
const currentRun = (r) => ({
  id: r.id, run_attempt: r.attempt, head_sha: r.sha, status: "completed", conclusion: r.conclusion,
  head_repository: { full_name: repo }, head_branch: r.branch, path: ".github/workflows/ci.yml",
});

test("declared jobs are the 12 actual legs plus the independent evidence job", () => {
  assert.equal(FULL_CI_JOBS.length, 13);
  assert.equal(assessFullCiRun(run, rows()).outcome, "verified");
  assert.equal(assessFullCiRun({ ...run, conclusion: "cancelled" }, rows()).outcome, "unverified");
  assert.equal(assessFullCiRun({ ...run, conclusion: "failure" }, rows()).outcome, "unverified");
});

test("all required results, including Mac and evidence, fail closed", () => {
  for (const name of ["verify-macos", "gw10-verify-macos", "ui-verify-macos", "evidence", "dep-guard"]) {
    for (const conclusion of ["failure", "skipped", "cancelled", "abandoned", "timed_out", "mystery"]) {
      const assessed = assessFullCiRun(run, altered(name, { conclusion }));
      assert.equal(assessed.outcome, "failure");
      assert.ok(assessed.reasons.some((r) => r.includes(name)));
    }
    const missing = assessFullCiRun(run, rows().filter((row) => row.name !== name));
    assert.equal(missing.outcome, "failure");
    assert.ok(missing.reasons.some((r) => r.includes(name)));
  }
  assert.equal(assessFullCiRun(run, [...rows(), { ...rows()[0], name: "unclassified" }]).outcome, "failure");
  assert.equal(assessFullCiRun(run, altered("rt-verify", { steps: [step, step] })).outcome, "failure");
  assert.equal(assessFullCiRun(run, altered("rt-verify", { steps: [{ ...step, conclusion: "failure" }] })).outcome, "failure");
});

test("legacy summary-only red is not a failed product lane and old green cannot verify", () => {
  const legacy = rows().map((row) => ({ ...row, steps: [] }));
  const gate = { ...legacy[0], name: "ci-summary", id: 199, conclusion: "success" };
  assert.equal(assessFullCiRun(run, [...legacy, gate]).outcome, "legacy-success");
  assert.equal(assessFullCiRun({ ...run, conclusion: "failure" }, [...legacy, { ...gate, conclusion: "failure" }]).outcome, "unverified");
  const broken = legacy.map((row) => row.name === "verify-macos" ? { ...row, conclusion: "cancelled" } : row);
  assert.equal(assessFullCiRun({ ...run, conclusion: "failure" }, [...broken, gate]).outcome, "failure");
});

test("partial rerun reuses matching earlier jobs, rejects inconsistent attempts and future rows", async () => {
  const rerun = { ...run, attempt: 2 };
  const exact = [{ ...rows(2)[0], steps: [{ ...step }] }];
  const old = rows(1).map((job) => job.name === exact[0].name ? { ...job, conclusion: "failure" } : job);
  const request = (all) => async (url) => {
    if (url.endsWith("/42")) return currentRun(rerun);
    const jobs = url.includes("/attempts/2/") ? exact : all;
    return { total_count: jobs.length, jobs };
  };
  const observed = await readFullCiAttempt(request([...old, ...exact]), repo, rerun);
  assert.equal(assessFullCiRun(rerun, observed).outcome, "verified");
  await assert.rejects(readFullCiAttempt(request([...old, { ...exact[0], steps: [] }]), repo, rerun), /disagree/);
  await assert.rejects(readFullCiAttempt(request([...old, { ...exact[0], run_attempt: 3 }]), repo, rerun), /ambiguous/);
});

test("Jobs API rejects wrong run, wrong SHA, absent/duplicate rows and run-rerun races", async () => {
  for (const bad of [
    [{ ...rows()[0], head_sha: other }, ...rows().slice(1)],
    [{ ...rows()[0], run_id: 9 }, ...rows().slice(1)],
    [rows()[0], ...rows()],
    [],
  ]) {
    await assert.rejects(readFullCiAttempt(async () => ({ total_count: bad.length, jobs: bad }), repo, run));
  }
  await assert.rejects(readFullCiAttempt(async (url) => url.endsWith("/42") ?
    { ...currentRun(run), run_attempt: 2 } : { total_count: rows().length, jobs: rows() }, repo, run), /changed/);
});

test("Jobs API reads every page and rejects missing rows and changed totals", async () => {
  const list = Array.from({ length: 105 }, (_, i) => ({ ...rows()[0], id: i + 1, name: "row-" + i }));
  const request = (secondTotal = list.length) => async (url) => {
    if (url.endsWith("/42")) return currentRun(run);
    if (/[?&]page=1(?:&|$)/.test(url)) return { total_count: list.length, jobs: list.slice(0, 100) };
    return { total_count: secondTotal, jobs: list.slice(100) };
  };
  assert.equal((await readFullCiAttempt(request(), repo, run)).length, list.length);
  await assert.rejects(readFullCiAttempt(request(list.length + 1), repo, run));
  await assert.rejects(readFullCiAttempt(async () => ({ total_count: 15, jobs: [] }), repo, run));
});

test("real checkout on a candidate ref must match revision and optional expected SHA", () => {
  const dir = mkdtempSync(join(tmpdir(), "sv-full-ci-checkout-"));
  const script = fileURLToPath(new URL("./check-full-ci-checkout.sh", import.meta.url));
  try {
    execFileSync("git", ["init", "-q"], { cwd: dir });
    execFileSync("git", ["-c", "user.name=Fixture", "-c", "user.email=fixture@example.test",
      "commit", "-q", "--allow-empty", "-m", "candidate"], { cwd: dir });
    const actual = execFileSync("git", ["rev-parse", "HEAD"], { cwd: dir, encoding: "utf8" }).trim();
    const check = (event, expected) => spawnSync("bash", [script], {
      cwd: dir, env: { ...process.env, GITHUB_SHA: event, CI_EXPECTED_SHA: expected, GITHUB_OUTPUT: "" },
    }).status;
    assert.equal(check(actual, ""), 0);
    assert.equal(check(actual, actual), 0);
    assert.equal(check(actual, actual.toUpperCase()), 0);
    assert.notEqual(check(other, ""), 0);
    assert.notEqual(check(other, actual), 0);
    assert.notEqual(check(actual, other), 0);
    assert.notEqual(check(actual, "main"), 0);
    assert.notEqual(check(actual, actual.slice(0, 7)), 0);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
