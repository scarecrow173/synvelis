import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { mkdtempTestTmp } from "./test-tmp.mjs";
import { assessFullCiRun, CHECKOUT_STEP, FULL_CI_JOBS, V2_JOBS, V4_CHECKOUT_STEP, V4_DEP_STEPS, V4_JOBS, V10_CHECKOUT_STEP, V10_PACKED_STEPS, V9_CHECKOUT_STEP, V9_PACKED_STEPS, V8_CHECKOUT_STEP, V8_PACKED_STEPS, V7_CHECKOUT_STEP, V7_PACKED_STEPS, V6_CHECKOUT_STEP, V6_PACKED_STEPS, V5_CHECKOUT_STEP, V5_REQUIRED_JOBS, V5_OBSERVED_JOB, V5_PACKED_STEPS, readFullCiAttempt } from "./full-ci-proof.mjs";

const sha = "a".repeat(40);
const other = "b".repeat(40);
const repo = "scarecrow173/synvelis";
const run = { id: 42, attempt: 1, sha, branch: "main", conclusion: "success" };
const step = { name: "Verify actual checkout SHA (v3)", status: "completed", conclusion: "success", number: 2 };
const rows = (attempt = 1, names = FULL_CI_JOBS) => names.map((name, i) => ({
  id: 100 * attempt + i, run_id: run.id, run_attempt: attempt, head_sha: sha,
  name, status: "completed", conclusion: "success", steps: [step],
}));
const altered = (name, update) => rows().map((row) => row.name === name ? { ...row, ...update } : row);
const currentRun = (r) => ({
  id: r.id, run_attempt: r.attempt, head_sha: r.sha, status: "completed", conclusion: r.conclusion,
  head_repository: { full_name: repo }, head_branch: r.branch, path: ".github/workflows/ci.yml",
});

test("only 9 current jobs and versioned checkout proof verify the run", () => {
  assert.equal(CHECKOUT_STEP, step.name);
  assert.equal(FULL_CI_JOBS.length, 9);
  assert.equal(assessFullCiRun(run, rows()).outcome, "verified");
  assert.equal(assessFullCiRun({ ...run, conclusion: "cancelled" }, rows()).outcome, "unverified");
  assert.equal(assessFullCiRun({ ...run, conclusion: "failure" }, rows()).outcome, "unverified");
});

test("all required results, including Mac and dependency verification, fail closed", () => {
  for (const name of ["verify-macos", "gw10-verify-macos", "dep-guard"]) {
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

const withEvidence = (legs, stepName = "Verify actual checkout SHA (v1)", attempt = 1) => {
  const steps = stepName == null ? [] : [{ ...step, name: stepName }];
  return [...legs, { ...legs[0], name: "evidence", id: attempt * 100 + 98 }]
    .map((job) => ({ ...job, steps }));
};

const v4Rows = (attempt = 1) => rows(attempt, V4_JOBS).map((job) => ({
  ...job, steps: [{ ...step, name: V4_CHECKOUT_STEP }, ...(job.name === "verify (ubuntu-latest)"
    ? V4_DEP_STEPS.map((name, i) => ({ ...step, name, number: i + 3 })) : [])],
}));

test("v4 verifies exactly the eight lanes with the Linux dependency steps, while v3 remains valid", () => {
  const valid = v4Rows();
  assert.equal(V4_JOBS.length, 8);
  assert.equal(assessFullCiRun(run, valid).outcome, "verified");
  assert.equal(assessFullCiRun(run, rows()).outcome, "verified");
  for (const name of V4_DEP_STEPS) {
    for (const state of ["missing", "skipped", "failure", "duplicate"]) {
      const steps = valid[0].steps.filter((s) => s.name !== name);
      const target = valid[0].steps.find((s) => s.name === name);
      if (state === "duplicate") steps.push(target, target);
      else if (state !== "missing") steps.push({ ...target, conclusion: state });
      const mutated = [{ ...valid[0], steps }, ...valid.slice(1)];
      assert.equal(assessFullCiRun(run, mutated).outcome, "failure", name + ": " + state);
    }
  }
  assert.equal(assessFullCiRun(run, [{ ...valid[0], steps: [step] }, ...valid.slice(1)]).outcome, "failure");
  assert.equal(assessFullCiRun(run, [...valid, rows().at(-1)]).outcome, "failure");
});

test("v4 partial rerun keeps the exact verified dependency evidence from its own generation", async () => {
  const rerun = { ...run, attempt: 2 };
  const exact = [v4Rows(2)[1]];
  const request = (earlier) => async (url) => {
    if (url.endsWith("/42")) return currentRun(rerun);
    const jobs = url.includes("/attempts/2/") ? exact : [...earlier, ...exact];
    return { total_count: jobs.length, jobs };
  };
  assert.equal(assessFullCiRun(rerun, await readFullCiAttempt(request(v4Rows()), repo, rerun)).outcome, "verified");
  assert.equal(assessFullCiRun(rerun, await readFullCiAttempt(request(rows()), repo, rerun)).outcome, "failure");
});

test("packed v6 Linux proof uses Clippy as type-check evidence while Windows keeps cargo check", () => {
  const linux = V6_PACKED_STEPS["verify (ubuntu-latest)"];
  const windows = V6_PACKED_STEPS["verify (windows-latest)"];
  for (const check of [
    "Type-check workspace (mise run check-full)",
    "Check synvelis-app native feature (mise run check-app-native)",
    "Check synvelis-app gpui-test feature (mise run check-app-gpui)",
  ]) {
    assert.ok(!linux.includes(check), check);
    assert.ok(windows.includes(check), check);
  }
  for (const lint of [
    "Lint workspace (mise run lint-full)",
    "Lint synvelis-app native feature (mise run lint-app-native)",
    "Lint synvelis-app gpui-test feature (mise run lint-app-gpui)",
  ]) {
    assert.ok(linux.includes(lint), lint);
    assert.ok(!windows.includes(lint), lint);
  }
});

for (const [generation, checkout, inventory] of [
  ["v5", V5_CHECKOUT_STEP, V5_PACKED_STEPS],
  ["v6", V6_CHECKOUT_STEP, V6_PACKED_STEPS],
  ["v7", V7_CHECKOUT_STEP, V7_PACKED_STEPS],
  ["v8", V8_CHECKOUT_STEP, V8_PACKED_STEPS],
  ["v9", V9_CHECKOUT_STEP, V9_PACKED_STEPS],
  ["v10", V10_CHECKOUT_STEP, V10_PACKED_STEPS],
]) {
  const packedRows = (attempt = 1, mac = "success") =>
    rows(attempt, mac == null ? V5_REQUIRED_JOBS : [...V5_REQUIRED_JOBS, V5_OBSERVED_JOB]).map((job) => {
      const observed = job.name === V5_OBSERVED_JOB;
      const name = job.name;
      const steps = [{ ...step, name: checkout }, ...(inventory[name] ?? [])
        .map((name, index) => ({ ...step, name, number: 3 + index }))];
      return observed ? { ...job, conclusion: mac, steps: mac === "skipped" ? [] : steps } : { ...job, steps };
    });

  // This is the upstream reader interface seam, not a substitute for its later
  // installed-package/Hosted equivalence check.
  function observeMac(jobs, { name, checkoutStep }) {
    assert.equal(name, V5_OBSERVED_JOB);
    assert.equal(checkoutStep, checkout);
    const mac = jobs.find((job) => job.name === name);
    return { name, conclusion: mac?.conclusion ?? "missing", reportedConclusion: mac?.conclusion ?? null };
  }
  const evaluatePacked = (j, r = run) => assessFullCiRun(r, j, { assessObservedLeg: observeMac });

  test(generation + " packed is dormant without the pinned observer and older Mac obligations stay required", () => {
    assert.equal(V5_REQUIRED_JOBS.length, 5);
    assert.equal(assessFullCiRun(run, packedRows()).outcome, "unverified");
    assert.equal(evaluatePacked(packedRows()).outcome, "verified");
    for (const old of [altered("verify-macos", { conclusion: "failure" }),
      v4Rows().map((job) => job.name === "verify-macos" ? { ...job, conclusion: "failure" } : job)]) {
      assert.equal(evaluatePacked(old).outcome, "failure");
    }
  });

  test(generation + " packed required checkout, retained RT/native/GW10/MSRV checks and exact job set fail closed", () => {
    const all = packedRows();
    assert.equal(Object.values(inventory).flat().length, generation === "v5" ? 43 : generation === "v6" ? 40 : generation === "v7" ? 49 : generation === "v8" ? 55 : generation === "v9" ? 57 : 59);
    const otherCheckout = generation === "v10" ? V9_CHECKOUT_STEP : generation === "v9" ? V8_CHECKOUT_STEP : generation === "v5" ? V6_CHECKOUT_STEP : V5_CHECKOUT_STEP;
    const mixed = structuredClone(all);
    mixed[0].steps[0].name = otherCheckout;
    assert.notEqual(evaluatePacked(mixed).outcome, "verified");
    for (const [name, expected] of Object.entries(inventory)) {
      for (const proof of [checkout, ...expected]) {
        for (const state of ["missing", "duplicate", "failure", "skipped"]) {
          const mutation = all.map((job) => {
            if (job.name !== name) return job;
            const steps = job.steps.filter((s) => s.name !== proof);
            const target = job.steps.find((s) => s.name === proof);
            if (state === "duplicate") steps.push(target, target);
            else if (state !== "missing") steps.push({ ...target, conclusion: state });
            return { ...job, steps };
          });
          assert.equal(evaluatePacked(mutation).outcome, "failure", [name, proof, state].join(" / "));
        }
      }
      assert.equal(evaluatePacked(all.filter((job) => job.name !== name)).outcome, "failure");
    }
    assert.equal(evaluatePacked([...all, { ...all[0], name: "unexpected" }]).outcome, "failure");
    assert.equal(evaluatePacked([...all, { ...rows().at(-1), run_attempt: 2 }]).outcome, "failure");
  });

  test(generation + " only a concrete matching Mac-only failure explains a failure aggregate in the packed era", () => {
    for (const mac of ["success", "failure", "timed_out", "cancelled", "skipped", null]) {
      const success = evaluatePacked(packedRows(1, mac));
      assert.equal(success.outcome, "verified");
      assert.equal(success.observedJobs[0].conclusion, mac ?? "missing");
      const failed = evaluatePacked(packedRows(1, mac), { ...run, conclusion: "failure" });
      assert.equal(failed.outcome, ["failure", "timed_out"].includes(mac) ? "verified" : "unverified");
      assert.equal(evaluatePacked(packedRows(1, mac), { ...run, conclusion: "cancelled" }).outcome, "unverified");
    }
    assert.equal(evaluatePacked(packedRows(1, "failure").map((job) => job.name === "msrv-verify"
      ? { ...job, conclusion: "failure" } : job), { ...run, conclusion: "failure" }).outcome, "failure");
    const inconsistent = assessFullCiRun({ ...run, conclusion: "failure" }, packedRows(1, "cancelled"), {
      assessObservedLeg() { return { name: V5_OBSERVED_JOB, conclusion: "failure", reportedConclusion: "failure" }; },
    });
    assert.equal(inconsistent.outcome, "unverified");
  });

  test(generation + " packed reruns consult earlier jobs for a truthful observer but never accept mixed generations", async () => {
    const rerun = { ...run, attempt: 2 };
    const exact = packedRows(2, null);
    const request = (earlier) => async (url) => {
      if (url.endsWith("/42")) return currentRun(rerun);
      const jobs = url.includes("/attempts/2/") ? exact : [...earlier, ...exact];
      return { total_count: jobs.length, jobs };
    };
    const preserved = evaluatePacked(await readFullCiAttempt(request(packedRows(1, "cancelled")), repo, rerun), rerun);
    assert.equal(preserved.outcome, "verified");
    assert.equal(preserved.observedJobs[0].conclusion, "cancelled");
    const failureRerun = { ...rerun, conclusion: "failure" };
    const priorObserverFailure = evaluatePacked([...packedRows(1, "failure"), ...exact], failureRerun);
    assert.equal(priorObserverFailure.outcome, "unverified");
    const mixed = evaluatePacked(await readFullCiAttempt(request(v4Rows()), repo, rerun), rerun);
    assert.equal(mixed.outcome, "failure");
  });

  test(generation + " packed reruns cannot inherit stale successes across a missing attempt", async () => {
    const rerun = { ...run, attempt: 3 };
    const first = packedRows(1, "cancelled");
    const second = [packedRows(2, null)[0]];
    const currentMarked = [packedRows(3, null)[0]];
    const currentUnmarked = [packedRows(3, "skipped").at(-1)];
    for (const exact of [currentMarked, currentUnmarked]) {
      const request = (prior) => async (url) => {
        if (url.endsWith("/42")) return currentRun(rerun);
        const jobs = url.includes("/attempts/3/") ? exact : [...prior, ...exact];
        return { total_count: jobs.length, jobs };
      };
      await assert.rejects(readFullCiAttempt(request(first), repo, rerun), /packed Full CI history is missing an attempt/);
      const complete = await readFullCiAttempt(request([...first, ...second]), repo, rerun);
      assert.equal(evaluatePacked(complete, rerun).outcome, "verified");
    }
  });

}

test("current runs with all skip, missing lanes, or missing checkout proof never adopt an old profile", () => {
  const absent = { ...run, conclusion: "failure" };
  const noSteps = rows().map((job) => ({ ...job, steps: [] }));
  assert.equal(assessFullCiRun(run, noSteps).outcome, "failure");
  assert.equal(assessFullCiRun(absent, noSteps.map((job) => ({ ...job, conclusion: "skipped" }))).outcome, "failure");
  assert.equal(assessFullCiRun(run, []).outcome, "failure");
  const partial = assessFullCiRun(run, noSteps.slice(0, 2));
  assert.equal(partial.outcome, "failure");
  assert.equal(partial.legacy, false);
  assert.ok(partial.reasons.includes("verify-macos: required lane missing"));
});

test("historical 13- and 14-job successes only bound history; aggregate-only red is not real failure", () => {
  const old13 = withEvidence(rows(1, V2_JOBS));
  const old14 = withEvidence(rows(1, V2_JOBS), null);
  old14.push({ ...old14[0], name: "ci-summary", id: 199 });
  const failed = { ...run, conclusion: "failure" };
  for (const jobs of [old13, old14]) {
    assert.equal(assessFullCiRun(run, jobs).outcome, "legacy-success");
    for (const gate of jobs.filter((j) => ["evidence", "ci-summary"].includes(j.name))) {
      assert.equal(assessFullCiRun(failed, jobs.map((j) =>
        j.name === gate.name ? { ...j, conclusion: "failure" } : j)).outcome, "unverified");
    }
    const broken = jobs.map((j) => j.name === "verify-macos" ? { ...j, conclusion: "cancelled" } : j);
    assert.equal(assessFullCiRun(failed, broken).outcome, "failure");
    assert.equal(assessFullCiRun(failed, broken).legacy, true);
  }
  assert.equal(assessFullCiRun(run, old13.filter((j) => j.name !== "evidence")).outcome, "unverified");
  assert.equal(assessFullCiRun(run, rows().map((j, i) => i ? j : { ...j, steps: old13[0].steps })).outcome, "failure");
  assert.equal(assessFullCiRun(run, [...rows(), old13.at(-1)]).outcome, "failure");
  assert.equal(assessFullCiRun(run, rows().map((j) => ({ ...j, steps: old13[0].steps }))).outcome, "unverified");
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

test("old 13-job partial rerun checks for evidence even if all 12 actual legs reran", async () => {
  const rerun = { ...run, attempt: 2 };
  const oldEvidence = withEvidence(rows(1, V2_JOBS)).at(-1);
  const exact = withEvidence(rows(2, V2_JOBS), undefined, 2).slice(0, 12);
  const looked = [];
  const request = async (url) => {
    looked.push(url);
    if (url.endsWith("/42")) return currentRun(rerun);
    const jobs = url.includes("/attempts/2/") ? exact : [oldEvidence, ...exact];
    return { total_count: jobs.length, jobs };
  };
  assert.equal(assessFullCiRun(rerun, await readFullCiAttempt(request, repo, rerun)).outcome, "legacy-success");
  assert.ok(looked.some((url) => url.includes("filter=all")));
});

test("unmarked 12 legs in a legacy partial rerun recover only the confirmed old fourteen-job shape", async () => {
  const rerun = { ...run, attempt: 2 };
  const old = withEvidence(rows(1, V2_JOBS), null);
  old.push({ ...old[0], id: 199, name: "ci-summary" });
  const exact = rows(2, V2_JOBS).map((job) => ({ ...job, steps: [] }));
  for (const [history, outcome] of [[old, "legacy-success"], [[], "failure"]]) {
    const looked = [];
    const request = async (url) => {
      looked.push(url);
      if (url.endsWith("/42")) return currentRun(rerun);
      const jobs = url.includes("/attempts/2/") ? exact : [...history, ...exact];
      return { total_count: jobs.length, jobs };
    };
    const assess = assessFullCiRun(rerun, await readFullCiAttempt(request, repo, rerun));
    assert.equal(assess.outcome, outcome);
    assert.ok(looked.some((url) => url.includes("filter=all")));
  }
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
  const dir = mkdtempTestTmp("sv-full-ci-checkout-");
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

test("v2 keeps every historical UI result; v3 rejects retired legs and mixed attempts", () => {
  const old = rows(1, V2_JOBS).map(j => ({ ...j, steps: [{ ...step, name: "Verify actual checkout SHA (v2)" }] }));
  const ui = old.filter(j => j.name.startsWith("ui-verify"));
  assert.equal(ui.length, 3);
  assert.equal(assessFullCiRun(run, old).outcome, "verified");
  for (const leg of ui) {
    assert.equal(assessFullCiRun(run, old.filter(j => j !== leg)).outcome, "failure");
    assert.equal(assessFullCiRun(run, old.map(j => j === leg ? {...j, conclusion:"failure"} : j)).outcome, "failure");
  }
  assert.equal(assessFullCiRun(run, [...rows(), { ...ui[0], steps:[] }]).outcome, "failure");
  assert.equal(assessFullCiRun(run, [old[0], ...rows(2)]).outcome, "failure");
});
