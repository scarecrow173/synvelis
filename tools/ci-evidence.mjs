// Evidence retains the existing non-Mac gate and observed Mac report.
// Full CI checkout and required-jobs proof runs in the subscribers.
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

// --- Leg universe ------------------------------------------------------------
// Every lane leg ci.yml schedules on every trigger, keyed by its exact
// GitHub check name. With no lane `if:` conditions a matrix lane always
// expands to one jobs-API entry per leg — skip-collapsed placeholders
// cannot occur and, if observed, indicate contract drift: they are
// rejected as unclassified jobs below.
const REQUIRED_LEGS = [
  { lane: "verify", os: "ubuntu-latest", name: "verify (ubuntu-latest)" },
  { lane: "verify", os: "windows-latest", name: "verify (windows-latest)" },
  { lane: "rt-verify", os: "ubuntu-latest", name: "rt-verify" },
  { lane: "gw10-verify", os: "ubuntu-latest", name: "gw10-verify (ubuntu-latest)" },
  { lane: "gw10-verify", os: "windows-latest", name: "gw10-verify (windows-latest)" },
  { lane: "msrv-verify", os: "ubuntu-latest", name: "msrv-verify" },
  { lane: "ui-verify", os: "ubuntu-latest", name: "ui-verify (ubuntu-latest)" },
  { lane: "ui-verify", os: "windows-latest", name: "ui-verify (windows-latest)" },
  { lane: "dep-guard", os: "ubuntu-latest", name: "dep-guard" },
];

// Mac legs remain observed-only in the separate evidence report.
const MACOS_LEGS = [
  { lane: "verify", os: "macos-latest", name: "verify-macos" },
  { lane: "gw10-verify", os: "macos-latest", name: "gw10-verify-macos" },
  { lane: "ui-verify", os: "macos-latest", name: "ui-verify-macos" },
];

// The evidence job cannot grade itself.
const GATE_JOBS = ["evidence"];

// Standing declared-not-run verification rows: capability-separated
// checks that are not jobs in this workflow. Never counted as Pass —
// each carries a reason and is managed under separate acceptance.
const DECLARED_NOT_RUN = [
  { lane: "RF-GT-01 Browser DOM/Accessibility Playwright", status: "NotRun", reason: "ruviform harness landed (#310); synvelis lane adoption not implemented" },
  { lane: "RF-GT-02 IPC conformance fixture", status: "NotRun", reason: "ruviform #311 landed; synvelis lane adoption not implemented" },
  { lane: "RF-GT-03/04 Secure Test Host / OS Driver + SV-GUI-05", status: "NotRun", reason: "ruviform #312/#313, synvelis #114 not implemented" },
  { lane: "Visual Golden", status: "NotRun", reason: "ruviform #314 not implemented" },
  { lane: "Recording real Device/Plugin Binding/PPQN-MIDI/Automation feature lanes", status: "NotRun", reason: "feature implementations pending (#115-#134)" },
  { lane: "AudioLens consumer regression", status: "NotRun", reason: "ruviform #294 / audio-lens #142 ownership" },
];

// --- Gate --------------------------------------------------------------------

const FAIL_CONCLUSIONS = new Set(["failure", "timed_out", "action_required", "startup_failure", "neutral", "stale"]);

function jobVerdict(job) {
  if (!job) return "not-run";
  if (job.status !== "completed") return "not-run";
  if (job.conclusion === "success") return "pass";
  if (job.conclusion === "skipped") return "skipped";
  if (job.conclusion === "cancelled") return "cancelled";
  if (FAIL_CONCLUSIONS.has(job.conclusion)) return "fail";
  return "fail"; // unknown conclusion -> fail-closed
}

function pickJob(entries, attempt) {
  if (!entries || entries.length === 0) return undefined;
  if (attempt !== undefined) {
    const eligible = entries.filter((e) => (e.run_attempt ?? 1) <= attempt);
    if (eligible.length > 0) return eligible.reduce((a, b) => ((a.run_attempt ?? 1) >= (b.run_attempt ?? 1) ? a : b));
  }
  return entries.reduce((a, b) => ((a.run_attempt ?? 1) >= (b.run_attempt ?? 1) ? a : b));
}

function durationMs(job) {
  if (!job?.started_at || !job?.completed_at) return null;
  return new Date(job.completed_at) - new Date(job.started_at);
}

/** Required non-Mac leg verdict and the separate observed Mac report. */
export function evaluateGate({ jobs, attempt, mode = "pr" }) {
  if (mode !== "pr") {
    return { ok: false, rows: [], violations: ["evidence supports only pr mode"], observed: [] };
  }
  const byName = new Map();
  for (const j of jobs ?? []) {
    const list = byName.get(j.name) ?? [];
    list.push(j);
    byName.set(j.name, list);
  }
  const violations = [];
  const rows = [];

  const jobLabel = (job) => (job ? `${job.status}/${job.conclusion ?? "-"}` : "absent");
  const evalLeg = (leg, required) => {
    const job = pickJob(byName.get(leg.name), attempt);
    const verdict = jobVerdict(job);
    rows.push({ name: leg.name, required, verdict, job });
    if (!required) return verdict;
    if (verdict === "skipped") violations.push(`'${leg.name}' was skipped — required lanes may never skip (skipped is not Pass)`);
    else if (verdict !== "pass") violations.push(`'${leg.name}' expected Pass but was ${verdict} (job: ${jobLabel(job)})`);
    return verdict;
  };

  for (const leg of REQUIRED_LEGS) evalLeg(leg, true);
  const observed = MACOS_LEGS.map((leg) => {
    const job = pickJob(byName.get(leg.name), attempt);
    const v = jobVerdict(job);
    return { name: leg.name, lane: leg.lane, os: leg.os, verdict: v === "not-run" ? "pending" : v, job };
  });

  for (const name of byName.keys()) {
    const known =
      REQUIRED_LEGS.some((l) => l.name === name) ||
      MACOS_LEGS.some((l) => l.name === name) ||
      GATE_JOBS.includes(name);
    if (!known) violations.push(`unclassified job '${name}' in this run — the leg universe in tools/ci-evidence.mjs is total over ci.yml`);
  }

  return { ok: violations.length === 0, rows, violations, observed };
}

// Includes the evidence job itself, which is not graded by its own gate.
export function expectedJobs() {
  return REQUIRED_LEGS.length + MACOS_LEGS.length + 1;
}

// --- Reporting ---------------------------------------------------------------

function mdEscape(s) {
  return String(s).replaceAll("|", "\\|");
}

function summaryMarkdown({ verdict, context }) {
  const lines = [];
  lines.push(`# evidence — ${context.event} ${context.ref}`);
  lines.push("");
  lines.push(`- run: ${context.runUrl} (attempt ${context.attempt})`);
  lines.push(`- commit: ${context.headSha}`);
  if (context.baseSha) lines.push(`- base: ${context.baseSha}`);
  lines.push(`- ruviform resolved SHA: ${context.ruviformSha}`);
  lines.push(`- gate verdict: **${verdict.ok ? "pass" : "FAIL"}**`);
  lines.push("");
  lines.push(`## SHA contract`);
  lines.push("");
  lines.push(`| field | value |`);
  lines.push(`|---|---|`);
  lines.push(`| expected_sha input | ${context.expectedSha ?? "<unset>"} |`);
  lines.push(`| checked-out HEAD | ${context.resolvedHead ?? context.headSha} |`);
  lines.push(`| github.sha (workflow revision) | ${context.headSha} |`);
  lines.push(`| ruviform resolved SHA | ${context.ruviformSha} |`);
  lines.push("");
  const requiredRows = verdict.rows.filter((r) => r.required);
  lines.push(`| lane leg | actual | verdict |`);
  lines.push(`|---|---|---|`);
  for (const r of requiredRows) {
    const job = r.job ? `${r.job.status}/${r.job.conclusion ?? "-"}` : "absent";
    lines.push(`| ${r.name} | ${job} | ${r.verdict} |`);
  }
  const observedRows = verdict.observed ?? [];
  if (observedRows.length > 0) {
    lines.push("");
    lines.push(`## Observed macOS legs (non-blocking — recorded, never counted as Pass/Fail)`);
    lines.push("");
    lines.push(`| lane leg | actual | verdict |`);
    lines.push(`|---|---|---|`);
    for (const o of observedRows) {
      const job = o.job ? `${o.job.status}/${o.job.conclusion ?? "-"}` : "absent";
      lines.push(`| ${o.name} | ${job} | ${o.verdict} |`);
    }
  }
  if (verdict.violations.length > 0) {
    lines.push("");
    lines.push(`## Violations`);
    lines.push("");
    for (const v of verdict.violations) lines.push(`- ${v}`);
  }
  lines.push("");
  lines.push(`## Declared NotRun/Unsupported lanes (never counted as Pass)`);
  lines.push("");
  lines.push(`| lane | status | reason |`);
  lines.push(`|---|---|---|`);
  for (const d of DECLARED_NOT_RUN) lines.push(`| ${mdEscape(d.lane)} | ${d.status} | ${mdEscape(d.reason)} |`);
  const totalMs = requiredRows.reduce((acc, r) => acc + (durationMs(r.job) ?? 0), 0);
  lines.push("");
  lines.push(`Total lane runner time: ${(totalMs / 60000).toFixed(1)} min`);
  return lines.join("\n");
}

// --- CLI ---------------------------------------------------------------------

function parseArgs(argv) {
  const args = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a.startsWith("--")) {
      const eq = a.indexOf("=");
      if (eq !== -1) args[a.slice(2, eq)] = a.slice(eq + 1);
      else if (i + 1 < argv.length && !argv[i + 1].startsWith("--")) args[a.slice(2)] = argv[++i];
      else args[a.slice(2)] = true;
    } else args._.push(a);
  }
  return args;
}

function main() {
  const [cmd, ...rest] = process.argv.slice(2);
  const args = parseArgs(rest);

  if (cmd === "lanes") {
    // Every leg name the run can produce besides the gate jobs —
    // diagnostic aid mirroring the retired tool's `lanes` subcommand.
    for (const l of [...REQUIRED_LEGS, ...MACOS_LEGS]) process.stdout.write(`${l.name}\n`);
    return;
  }

  if (cmd === "expected-jobs") {
    // Jobs-API entry-count floor for the collect step's bounded retry.
    process.stdout.write(`${expectedJobs()}\n`);
    return;
  }

  if (cmd === "gate") {
    const jobsPath = args.jobs ?? process.env.CI_JOBS_FILE;
    let jobs = [];
    try {
      const raw = JSON.parse(readFileSync(jobsPath, "utf8"));
      jobs = Array.isArray(raw) ? raw : raw.jobs;
    } catch {
      jobs = [];
    }
    if (!Array.isArray(jobs)) jobs = [];
    const attempt = Number(args.attempt ?? process.env.CI_RUN_ATTEMPT ?? 0) || undefined;
    const verdict = evaluateGate({ jobs, attempt });
    const context = {
      event: process.env.GITHUB_EVENT_NAME ?? "local",
      ref: process.env.GITHUB_REF_NAME ?? "",
      runUrl: process.env.CI_RUN_URL ?? `run ${process.env.GITHUB_RUN_ID ?? "?"}`,
      attempt: attempt ?? "?",
      headSha: process.env.CI_HEAD_SHA ?? process.env.GITHUB_SHA ?? "?",
      baseSha: process.env.CI_BASE_SHA ?? null,
      ruviformSha: process.env.CI_RUVIFORM_SHA ?? "n/a",
      expectedSha: process.env.CI_EXPECTED_SHA || null,
      resolvedHead: process.env.CI_RESOLVED_HEAD || null,
    };
    const md = summaryMarkdown({ verdict, context });
    const summaryPath = args.summary ?? process.env.GITHUB_STEP_SUMMARY;
    if (summaryPath) appendFileSync(summaryPath, md + "\n");
    else process.stdout.write(md + "\n");
    if (args.out) writeFileSync(args.out, JSON.stringify({ ...verdict, rows: verdict.rows.map(({ job, ...r }) => r), observed: (verdict.observed ?? []).map(({ job, ...o }) => o) }, null, 2) + "\n");
    for (const v of verdict.violations) process.stderr.write(`::error::${v}\n`);
    for (const o of verdict.observed ?? []) {
      if (o.verdict === "fail" || o.verdict === "cancelled") {
        process.stderr.write(`::warning::observed macOS leg '${o.name}' ${o.verdict} — non-blocking, recorded for audit\n`);
      }
    }
    if (!verdict.ok) process.exit(1);
    process.stdout.write(`evidence gate: all required lanes passed; evidence recorded\n`);
    return;
  }

  process.stderr.write("usage: ci-evidence.mjs gate|expected-jobs|lanes — see file header\n");
  process.exit(2);
}

const isMain = process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href;
if (isMain) main();
