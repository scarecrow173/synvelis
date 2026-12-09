import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const RUN_ID = "sv176-pd-native-dock-gate";
const SCHEMA = "sv176-pd-native-dock-gate/v1";
const LANE = "test-pd-native-dock-gate";
const OUT_DIR = path.resolve(
  ROOT,
  process.env.SYNVELIS_PD_GATE_OUT ?? path.join("target", "pd-native-dock-gate"),
);
const WORK_DIR = path.join(ROOT, "target", "pd-native-dock-gate", "work");
const L0_DIR = path.join(WORK_DIR, "l0");
const L1_DIR = path.join(WORK_DIR, "l1");
const LOG_DIR = path.join(WORK_DIR, "logs");

for (const dir of [OUT_DIR, L0_DIR, L1_DIR, LOG_DIR]) {
  mkdirSync(dir, { recursive: true });
}

function gitSha() {
  const result = spawnSync("git", ["rev-parse", "HEAD"], {
    cwd: ROOT,
    encoding: "utf8",
  });
  return result.status === 0 ? result.stdout.trim() : null;
}

function ruviformResolvedSha() {
  const lock = readFileSync(path.join(ROOT, "Cargo.lock"), "utf8");
  const match = lock.match(
    /name = "ruviform-plugin-core"\r?\nversion = "[^"]+"\r?\nsource = "git\+https:\/\/github\.com\/scarecrow173\/ruviform\.git#([0-9a-f]{40})"/,
  );
  return match?.[1] ?? null;
}

function runStep(name, command, args, extraEnv = {}) {
  const started = Date.now();
  const result = spawnSync(command, args, {
    cwd: ROOT,
    env: { ...process.env, ...extraEnv },
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  const elapsedMs = Date.now() - started;
  writeFileSync(path.join(LOG_DIR, `${name}.stdout.log`), result.stdout ?? "");
  writeFileSync(path.join(LOG_DIR, `${name}.stderr.log`), result.stderr ?? "");
  if (result.error) {
    writeFileSync(path.join(LOG_DIR, `${name}.spawn-error.log`), String(result.error));
  }
  return {
    name,
    command,
    args,
    status: result.status,
    signal: result.signal,
    spawn_error: result.error ? String(result.error) : null,
    elapsed_ms: elapsedMs,
  };
}

function readCaseLines(dir) {
  if (!existsSync(dir)) {
    return [];
  }
  const rows = [];
  for (const name of readdirSync(dir).filter((name) => name.endsWith(".jsonl")).sort()) {
    const file = path.join(dir, name);
    for (const line of readFileSync(file, "utf8").split(/\r?\n/)) {
      if (line.trim().length === 0) {
        continue;
      }
      rows.push({ file: name, row: JSON.parse(line) });
    }
  }
  return rows;
}

function caseOrder(row) {
  const order = [
    "production-l0-endpoint-vst3",
    "production-l0-endpoint-clap",
    "production-same-instance-vst3-test_editor",
    "production-same-instance-clap-test_editor",
    "production-same-instance-vst3-test_gain",
    "production-same-instance-clap-test_gain",
  ];
  const index = order.indexOf(row.case);
  return index === -1 ? order.length : index;
}

function verdictFor(rows, caseName) {
  return rows.find(({ row }) => row.case === caseName)?.row?.verdict ?? "missing";
}

function detailFor(rows, caseName) {
  return rows.find(({ row }) => row.case === caseName)?.row?.detail ?? null;
}

function fail(message, commands) {
  const summary = {
    type: "summary",
    schema: SCHEMA,
    run_id: RUN_ID,
    lane: LANE,
    execution: "fail",
    reason: message,
    commands,
  };
  writeFileSync(
    path.join(OUT_DIR, "pd-01-02-native-dock-gate.summary.json"),
    `${JSON.stringify(summary, null, 2)}\n`,
  );
  process.stdout.write(`${JSON.stringify(summary)}\n`);
  process.exit(1);
}

const commands = [];
commands.push(
  runStep("build-l1-runners", "cargo", [
    "build",
    "--locked",
    "-p",
    "synvelis-plugin-test-l1-runner",
  ]),
);
if (commands.at(-1).status !== 0) {
  fail("test-only L1 runner/fixture build failed", commands);
}

commands.push(
  runStep(
    "production-l0-boundary",
    "cargo",
    [
      "test",
      "--locked",
      "-p",
      "synvelis-app",
      "--test",
      "tim03_real_abi_process_oracle",
      "--",
      "--test-threads=1",
      "--nocapture",
    ],
    { SYNVELIS_TIM03_REAL_ABI_JSONL_DIR: L0_DIR },
  ),
);
if (commands.at(-1).status !== 0) {
  fail("production L0 endpoint-boundary oracle failed", commands);
}

commands.push(
  runStep(
    "production-l1-same-instance",
    "cargo",
    [
      "test",
      "--locked",
      "-p",
      "synvelis-app",
      "--test",
      "plugin_dock_probe",
      "production_registry_",
      "--",
      "--test-threads=1",
      "--nocapture",
    ],
    { SYNVELIS_PLUGIN_DOCK_PROBE_DIR: L1_DIR },
  ),
);
if (commands.at(-1).status !== 0) {
  fail("production L1 same-instance docked-open oracle failed", commands);
}

const rows = [...readCaseLines(L0_DIR), ...readCaseLines(L1_DIR)].sort((left, right) => {
  const byCase = caseOrder(left.row) - caseOrder(right.row);
  return byCase === 0 ? String(left.row.case).localeCompare(String(right.row.case)) : byCase;
});

const requiredCases = [
  "production-l0-endpoint-vst3",
  "production-l0-endpoint-clap",
  "production-same-instance-vst3-test_editor",
  "production-same-instance-clap-test_editor",
];
const missing = requiredCases.filter((caseName) => verdictFor(rows, caseName) === "missing");
if (missing.length > 0) {
  fail(`required blocker case rows missing: ${missing.join(", ")}`, commands);
}

const header = {
  type: "run",
  schema: SCHEMA,
  run_id: RUN_ID,
  lane: LANE,
  created_utc: new Date().toISOString(),
  os: process.platform,
  arch: process.arch,
  repo: {
    synvelis_sha: gitSha(),
    ruviform_resolved_sha: ruviformResolvedSha(),
  },
  purpose: "PD-01/PD-02 native-dock blocker gate; not a native-dock acceptance pass",
  commands: commands.map(({ name, command, args, status, signal, spawn_error, elapsed_ms }) => ({
    name,
    command,
    args,
    status,
    signal,
    spawn_error,
    elapsed_ms,
  })),
};

const jsonl = [
  JSON.stringify(header),
  ...rows.map(({ row }) => JSON.stringify(row)),
].join("\n");
writeFileSync(path.join(OUT_DIR, "pd-01-02-native-dock-gate.jsonl"), `${jsonl}\n`);

const pd01L0 = verdictFor(rows, "production-l0-endpoint-vst3");
const pd02L0 = verdictFor(rows, "production-l0-endpoint-clap");
const pd01L1 = verdictFor(rows, "production-same-instance-vst3-test_editor");
const pd02L1 = verdictFor(rows, "production-same-instance-clap-test_editor");
const summary = {
  type: "summary",
  schema: SCHEMA,
  run_id: RUN_ID,
  lane: LANE,
  execution: "pass",
  meaning_of_execution_pass:
    "the blocker oracle executed and recorded typed evidence; PD-01/PD-02 native dock remains unsupported",
  pd_native_dock: {
    "PD-01": "unsupported",
    "PD-02": "unsupported",
  },
  case_verdicts: {
    "PD-01": {
      production_l0_endpoint: pd01L0,
      production_l1_docked_open_test_editor: pd01L1,
    },
    "PD-02": {
      production_l0_endpoint: pd02L0,
      production_l1_docked_open_test_editor: pd02L1,
    },
  },
  first_failures: {
    production_l0: {
      vst3: detailFor(rows, "production-l0-endpoint-vst3"),
      clap: detailFor(rows, "production-l0-endpoint-clap"),
    },
    production_l1_docked_open: {
      vst3: detailFor(rows, "production-same-instance-vst3-test_editor"),
      clap: detailFor(rows, "production-same-instance-clap-test_editor"),
    },
  },
  axes: {
    child_hwnd: "notrun",
    pixels: "notrun",
    focus_input: "notrun",
    project_rt_noninterference: "notrun",
    native_dock_pass: false,
  },
  output: {
    jsonl: path.relative(ROOT, path.join(OUT_DIR, "pd-01-02-native-dock-gate.jsonl")),
    summary: path.relative(ROOT, path.join(OUT_DIR, "pd-01-02-native-dock-gate.summary.json")),
  },
};
writeFileSync(
  path.join(OUT_DIR, "pd-01-02-native-dock-gate.summary.json"),
  `${JSON.stringify(summary, null, 2)}\n`,
);
process.stdout.write(`${JSON.stringify(summary)}\n`);
