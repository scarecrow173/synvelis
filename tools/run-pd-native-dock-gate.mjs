import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { withLockedFixtureEnvironment } from "./run-fixture-test.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

export const RUN_ID = "sv176-pd-native-dock-gate";
export const SCHEMA = "sv176-pd-native-dock-gate/v2";
export const LANE = "test-pd-native-dock-gate";

export const ROW_PROVENANCE_CONTRACT = Object.freeze({
  l0_direct: Object.freeze({
    source: "l0",
    run_id: RUN_ID,
    scenario: "sv176.pd-native-dock-gate",
    driver: "synvelis-app+production-l0",
    meaning: "case rows minted directly by the gate-owned production L0 endpoint oracle",
  }),
  l1_nested_probe: Object.freeze({
    source: "l1",
    run_id: "rf631-plugin-dock",
    scenario: "sv176-plugin-dock-probe",
    driver: "synvelis-app+production-l1",
    meaning:
      "case rows minted by the nested plugin-dock probe; the nested probe identity is evidence provenance, not the gate run identity",
  }),
});

export const ARTIFACT_IDENTITY_CONTRACT = Object.freeze({
  l0_direct: Object.freeze({
    path: "observed.plugin_artifact.path",
    sha256: "observed.plugin_artifact.sha256",
    plugin_id: "observed.plugin_artifact.plugin_id",
    name: "observed.plugin_artifact.name",
    vendor: "observed.plugin_artifact.vendor",
    version: "observed.plugin_artifact.version",
  }),
  l1_nested_probe: Object.freeze({
    path: "observed.artifact",
    sha256: "observed.artifact_sha256",
    plugin_id: "observed.descriptor.id",
    name: "observed.descriptor.name",
    vendor: "observed.descriptor.vendor",
    version: "observed.descriptor.version",
  }),
});

const VST3_TEST_GAIN_IDENTITY = Object.freeze({
  plugin_id: "218a4f6d7c3b059ef1a24c68b9d37e51",
  name: "test_gain",
  vendor: "Ruviform Test",
  version: "0.0.0",
});

const CLAP_TEST_GAIN_IDENTITY = Object.freeze({
  plugin_id: "org.ruviform-test.clap-test-gain",
  name: "test_gain",
  vendor: "Ruviform Test",
  version: "0.0.0",
});

const VST3_TEST_EDITOR_IDENTITY = Object.freeze({
  plugin_id: "624c8a3f1e9d057ba6f348d9c2e75b81",
  name: "test_editor",
  vendor: "Ruviform Test",
  version: "0.0.0",
});

const CLAP_TEST_EDITOR_IDENTITY = Object.freeze({
  plugin_id: "org.ruviform-test.clap-test-editor",
  name: "test_editor",
  vendor: "Ruviform Test",
  version: "0.0.0",
});

const L0_BLOCKER_AXES = Object.freeze({
  production_load: "pass",
  same_instance_routing: "unsupported",
  mixer_operation: "notrun",
  child_hwnd: "notrun",
  pixels: "notrun",
  focus_input: "notrun",
  project_rt_noninterference: "notrun",
});

const L1_BLOCKER_AXES = Object.freeze({
  production_load: "pass",
  same_instance_routing: "pass",
  docked_open: "unsupported",
  mixer_operation: "notrun",
  child_hwnd: "notrun",
  pixels: "notrun",
  focus_input: "notrun",
  project_rt_noninterference: "notrun",
});

export const REQUIRED_CASES = Object.freeze([
  Object.freeze({
    name: "production-l0-endpoint-vst3",
    pdCase: "PD-01",
    source: "l0",
    verdict: "unsupported",
    axes: L0_BLOCKER_AXES,
    artifactIdentity: VST3_TEST_GAIN_IDENTITY,
  }),
  Object.freeze({
    name: "production-l0-endpoint-clap",
    pdCase: "PD-02",
    source: "l0",
    verdict: "unsupported",
    axes: L0_BLOCKER_AXES,
    artifactIdentity: CLAP_TEST_GAIN_IDENTITY,
  }),
  Object.freeze({
    name: "production-same-instance-vst3-test_editor",
    pdCase: "PD-01",
    source: "l1",
    verdict: "unsupported",
    axes: L1_BLOCKER_AXES,
    artifactIdentity: VST3_TEST_EDITOR_IDENTITY,
  }),
  Object.freeze({
    name: "production-same-instance-clap-test_editor",
    pdCase: "PD-02",
    source: "l1",
    verdict: "unsupported",
    axes: L1_BLOCKER_AXES,
    artifactIdentity: CLAP_TEST_EDITOR_IDENTITY,
  }),
]);

const CASE_ORDER = [
  "production-l0-endpoint-vst3",
  "production-l0-endpoint-clap",
  "production-same-instance-vst3-test_editor",
  "production-same-instance-clap-test_editor",
  "production-same-instance-vst3-test_gain",
  "production-same-instance-clap-test_gain",
];

function isObject(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function gitSha(root) {
  const result = spawnSync("git", ["rev-parse", "HEAD"], {
    cwd: root,
    encoding: "utf8",
  });
  return result.status === 0 ? result.stdout.trim() : null;
}

function ruviformResolvedSha(root) {
  const lock = readFileSync(path.join(root, "Cargo.lock"), "utf8");
  const match = lock.match(
    /name = "ruviform-plugin-core"\r?\nversion = "[^"]+"\r?\nsource = "git\+https:\/\/github\.com\/scarecrow173\/ruviform\.git#([0-9a-f]{40})"/,
  );
  return match?.[1] ?? null;
}

function executeStepWithLogs({ name, command, args, extraEnv, cwd, logDir }) {
  const started = Date.now();
  const result = spawnSync(command, args, {
    cwd,
    env: { ...process.env, ...extraEnv },
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  const elapsedMs = Date.now() - started;
  writeFileSync(path.join(logDir, `${name}.stdout.log`), result.stdout ?? "");
  writeFileSync(path.join(logDir, `${name}.stderr.log`), result.stderr ?? "");
  if (result.error) {
    writeFileSync(path.join(logDir, `${name}.spawn-error.log`), String(result.error));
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

export function readCaseLines(dir, source) {
  if (!existsSync(dir)) {
    return [
      {
        source,
        file: null,
        line: null,
        row: null,
        parse_error: `evidence directory missing: ${dir}`,
      },
    ];
  }
  const rows = [];
  for (const name of readdirSync(dir).filter((name) => name.endsWith(".jsonl")).sort()) {
    const file = path.join(dir, name);
    const lines = readFileSync(file, "utf8").split(/\r?\n/);
    lines.forEach((line, index) => {
      if (line.trim().length === 0) {
        return;
      }
      try {
        rows.push({ source, file: name, line: index + 1, row: JSON.parse(line), parse_error: null });
      } catch (error) {
        rows.push({
          source,
          file: name,
          line: index + 1,
          row: null,
          parse_error: error instanceof Error ? error.message : String(error),
        });
      }
    });
  }
  return rows;
}

function caseOrder(row) {
  const index = CASE_ORDER.indexOf(row.case);
  return index === -1 ? CASE_ORDER.length : index;
}

function entryLabel(entry) {
  return `${entry.source}/${entry.file ?? "<missing>"}${entry.line === null ? "" : `:${entry.line}`}`;
}

function expectedProvenance(source) {
  return source === "l0"
    ? ROW_PROVENANCE_CONTRACT.l0_direct
    : ROW_PROVENANCE_CONTRACT.l1_nested_probe;
}

function validateIdentityString(value, location, label, specName, problems) {
  if (typeof value !== "string" || value.length === 0) {
    problems.push(
      `${label}: required case ${specName} artifact identity ${location} is missing or empty`,
    );
    return false;
  }
  return true;
}

function validateIdentitySha256(value, location, label, specName, problems) {
  if (!validateIdentityString(value, location, label, specName, problems)) {
    return;
  }
  if (!/^[0-9a-f]{64}$/.test(value)) {
    problems.push(
      `${label}: required case ${specName} artifact identity ${location} is not a lowercase sha256 hex digest`,
    );
  }
}

function validateExpectedIdentity(actual, expected, location, label, specName, problems) {
  if (!validateIdentityString(actual, location, label, specName, problems)) {
    return;
  }
  if (actual !== expected) {
    problems.push(
      `${label}: required case ${specName} artifact identity ${location} is ${JSON.stringify(actual)}, expected ${JSON.stringify(expected)}`,
    );
  }
}

function validateArtifactIdentity(entry, spec, problems) {
  const row = entry.row;
  const label = entryLabel(entry);
  if (entry.source === "l0") {
    const artifact = row.observed.plugin_artifact;
    if (!isObject(artifact)) {
      problems.push(
        `${label}: required case ${spec.name} artifact identity observed.plugin_artifact is missing or not an object`,
      );
      return;
    }
    validateIdentityString(
      artifact.path,
      ARTIFACT_IDENTITY_CONTRACT.l0_direct.path,
      label,
      spec.name,
      problems,
    );
    validateIdentitySha256(
      artifact.sha256,
      ARTIFACT_IDENTITY_CONTRACT.l0_direct.sha256,
      label,
      spec.name,
      problems,
    );
    for (const field of ["plugin_id", "name", "vendor", "version"]) {
      validateExpectedIdentity(
        artifact[field],
        spec.artifactIdentity[field],
        ARTIFACT_IDENTITY_CONTRACT.l0_direct[field],
        label,
        spec.name,
        problems,
      );
    }
    return;
  }

  validateIdentityString(
    row.observed.artifact,
    ARTIFACT_IDENTITY_CONTRACT.l1_nested_probe.path,
    label,
    spec.name,
    problems,
  );
  validateIdentitySha256(
    row.observed.artifact_sha256,
    ARTIFACT_IDENTITY_CONTRACT.l1_nested_probe.sha256,
    label,
    spec.name,
    problems,
  );
  const descriptor = row.observed.descriptor;
  if (!isObject(descriptor)) {
    problems.push(
      `${label}: required case ${spec.name} artifact identity observed.descriptor is missing or not an object`,
    );
    return;
  }
  validateExpectedIdentity(
    descriptor.id,
    spec.artifactIdentity.plugin_id,
    ARTIFACT_IDENTITY_CONTRACT.l1_nested_probe.plugin_id,
    label,
    spec.name,
    problems,
  );
  for (const field of ["name", "vendor", "version"]) {
    validateExpectedIdentity(
      descriptor[field],
      spec.artifactIdentity[field],
      ARTIFACT_IDENTITY_CONTRACT.l1_nested_probe[field],
      label,
      spec.name,
      problems,
    );
  }
}

function validateRequiredShape(entry, spec, problems) {
  const row = entry.row;
  const label = entryLabel(entry);
  const provenance = expectedProvenance(entry.source);
  if (row.driver !== provenance.driver) {
    problems.push(
      `${label}: required case ${spec.name} has driver ${JSON.stringify(row.driver)}, expected ${provenance.driver}`,
    );
  }
  if (row.verdict !== spec.verdict) {
    problems.push(
      `${label}: required case ${spec.name} has verdict ${JSON.stringify(row.verdict)}; only the current unsupported blocker shape is accepted`,
    );
  }
  if (typeof row.detail !== "string" || row.detail.length === 0) {
    problems.push(`${label}: required case ${spec.name} has no detail string`);
  }
  if (!isObject(row.observed)) {
    problems.push(`${label}: required case ${spec.name} has no observed object`);
    return;
  }
  validateArtifactIdentity(entry, spec, problems);
  const rowPdCase = entry.source === "l0" ? row.pd_case : row.observed.pd_case;
  if (rowPdCase !== spec.pdCase) {
    problems.push(
      `${label}: required case ${spec.name} has pd_case ${JSON.stringify(rowPdCase)}, expected ${spec.pdCase}`,
    );
  }
  if (row.observed.native_dock_pass !== false) {
    problems.push(
      `${label}: required case ${spec.name} has native_dock_pass ${JSON.stringify(row.observed.native_dock_pass)}, expected false`,
    );
  }
  const axes = row.observed.pd_axes;
  if (!isObject(axes)) {
    problems.push(`${label}: required case ${spec.name} has no observed.pd_axes object`);
    return;
  }
  const expectedKeys = Object.keys(spec.axes).sort();
  const actualKeys = Object.keys(axes).sort();
  if (JSON.stringify(actualKeys) !== JSON.stringify(expectedKeys)) {
    problems.push(
      `${label}: required case ${spec.name} axes keys are ${actualKeys.join(",")}, expected ${expectedKeys.join(",")}`,
    );
  }
  for (const [axis, expected] of Object.entries(spec.axes)) {
    if (axes[axis] !== expected) {
      problems.push(
        `${label}: required case ${spec.name} axis ${axis} is ${JSON.stringify(axes[axis])}, expected ${expected}`,
      );
    }
  }
}

function requiredRowKey(source, caseName) {
  return `${source}:${caseName}`;
}

export function validateRowEntries(entries, { expectedRepoSha } = {}) {
  const problems = [];
  const rowsByCase = new Map();

  for (const entry of entries) {
    const label = entryLabel(entry);
    if (entry.parse_error !== null) {
      problems.push(`${label}: malformed evidence row: ${entry.parse_error}`);
      continue;
    }
    const row = entry.row;
    if (!isObject(row)) {
      problems.push(`${label}: malformed evidence row: top-level JSON value is not an object`);
      continue;
    }
    if (row.type !== "case") {
      problems.push(`${label}: malformed evidence row: type is ${JSON.stringify(row.type)}, expected "case"`);
    }
    if (typeof row.case !== "string" || row.case.length === 0) {
      problems.push(`${label}: malformed evidence row: case is missing or empty`);
      continue;
    }
    const provenance = expectedProvenance(entry.source);
    if (row.run_id !== provenance.run_id || row.scenario !== provenance.scenario) {
      problems.push(
        `${label}: stale or foreign ${provenance.source} row for ${row.case}: run/scenario ${JSON.stringify(row.run_id)}/${JSON.stringify(row.scenario)}, expected ${provenance.run_id}/${provenance.scenario}`,
      );
    }
    if (expectedRepoSha && row.environment?.repo_sha !== expectedRepoSha) {
      problems.push(
        `${label}: stale or foreign row for ${row.case}: environment.repo_sha ${JSON.stringify(row.environment?.repo_sha)}, expected ${expectedRepoSha}`,
      );
    }
    if (typeof row.verdict !== "string" || row.verdict.length === 0) {
      problems.push(`${label}: malformed evidence row for ${row.case}: verdict is missing or empty`);
    }
    if (!CASE_ORDER.includes(row.case)) {
      problems.push(`${label}: unexpected case row ${row.case} is outside schema v2`);
    } else {
      const requiredSpecs = REQUIRED_CASES.filter((spec) => spec.name === row.case);
      const exactSourceSpec = requiredSpecs.find((spec) => spec.source === entry.source);
      if (requiredSpecs.length > 0 && exactSourceSpec === undefined) {
        const expectedSources = requiredSpecs.map((spec) => spec.source).join(" or ");
        problems.push(
          `${label}: wrong-source row for required case ${row.case}: source ${entry.source}, expected ${expectedSources}; wrong-source rows cannot satisfy a required leg`,
        );
      } else if (requiredSpecs.length === 0 && row.verdict !== "unsupported") {
        problems.push(
          `${label}: non-required blocker row ${row.case} has verdict ${JSON.stringify(row.verdict)}; pass/fail/notrun rows never promote the gate`,
        );
      }
    }
    const key = requiredRowKey(entry.source, row.case);
    const rows = rowsByCase.get(key) ?? [];
    rows.push(entry);
    rowsByCase.set(key, rows);
  }

  for (const spec of REQUIRED_CASES) {
    const matches = rowsByCase.get(requiredRowKey(spec.source, spec.name)) ?? [];
    if (matches.length !== 1) {
      problems.push(
        `required case ${spec.name} must have exactly one current row; found ${matches.length}`,
      );
      continue;
    }
    validateRequiredShape(matches[0], spec, problems);
  }

  return { problems, rowsByCase };
}

function combineAxis(values) {
  if (values.includes("fail")) {
    return "fail";
  }
  if (values.includes("unsupported")) {
    return "unsupported";
  }
  if (values.includes("notrun")) {
    return "notrun";
  }
  if (values.every((value) => value === "pass")) {
    return "pass";
  }
  return "mixed";
}

function derivePdCaseSummary(l0Row, l1Row) {
  const l0Axes = l0Row.observed.pd_axes;
  const l1Axes = l1Row.observed.pd_axes;
  const axes = {
    production_load: combineAxis([l0Axes.production_load, l1Axes.production_load]),
    same_instance_routing: l0Axes.same_instance_routing,
    docked_open: l1Axes.docked_open,
    mixer_operation: combineAxis([l0Axes.mixer_operation, l1Axes.mixer_operation]),
    child_hwnd: combineAxis([l0Axes.child_hwnd, l1Axes.child_hwnd]),
    pixels: combineAxis([l0Axes.pixels, l1Axes.pixels]),
    focus_input: combineAxis([l0Axes.focus_input, l1Axes.focus_input]),
    project_rt_noninterference: combineAxis([
      l0Axes.project_rt_noninterference,
      l1Axes.project_rt_noninterference,
    ]),
  };
  const verdicts = [l0Row.verdict, l1Row.verdict];
  const verdict = verdicts.includes("fail")
    ? "fail"
    : verdicts.includes("unsupported")
      ? "unsupported"
      : verdicts.includes("notrun")
        ? "notrun"
        : verdicts.every((value) => value === "pass")
          ? "pass"
          : "mixed";
  const nativeDockPass =
    l0Row.observed.native_dock_pass === true &&
    l1Row.observed.native_dock_pass === true &&
    Object.values(axes).every((value) => value === "pass");
  return {
    verdict,
    native_dock_pass: nativeDockPass,
    axes,
    axis_evidence: {
      production_l0_endpoint: l0Axes,
      production_l1_docked_open_test_editor: l1Axes,
    },
  };
}

function requiredRow(rowsByCase, source, caseName) {
  return rowsByCase.get(requiredRowKey(source, caseName))[0].row;
}

function annotateRow(entry) {
  const provenance = expectedProvenance(entry.source);
  return {
    ...entry.row,
    pd_gate: {
      gate_run_id: RUN_ID,
      gate_schema: SCHEMA,
      evidence_level: entry.source === "l0" ? "l0_direct" : "l1_nested_probe",
      row_run_id: entry.row.run_id,
      row_scenario: entry.row.scenario,
      evidence_file: `${entry.source}/${entry.file}`,
      evidence_line: entry.line,
      current_row: true,
      provenance_meaning: provenance.meaning,
    },
  };
}

function relativeOutput(root, file) {
  return path.relative(root, file);
}

function writeSummary(root, outDir, summary) {
  const file = path.join(outDir, "pd-01-02-native-dock-gate.summary.json");
  writeFileSync(file, `${JSON.stringify(summary, null, 2)}\n`);
  return file;
}

function failureResult(root, outDir, reason, commands, problems = [], identity = null) {
  const summary = {
    type: "summary",
    schema: SCHEMA,
    run_id: RUN_ID,
    lane: LANE,
    created_utc: new Date().toISOString(),
    repo: identity,
    row_provenance_contract: ROW_PROVENANCE_CONTRACT,
    artifact_identity_contract: ARTIFACT_IDENTITY_CONTRACT,
    execution: "fail",
    meaning_of_execution_fail:
      "the blocker oracle did not establish the current unsupported blocker shape; this is not evidence about Native Dock capability",
    reason,
    problems,
    commands,
    output: {
      summary: relativeOutput(root, path.join(outDir, "pd-01-02-native-dock-gate.summary.json")),
    },
  };
  writeSummary(root, outDir, summary);
  return { exitCode: 1, summary };
}

function resetEvidenceDirectories(directories) {
  for (const dir of directories) {
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(dir, { recursive: true });
  }
}

export function runPdNativeDockGate(options = {}) {
  const root = options.root ?? ROOT;
  const outDir = path.resolve(
    root,
    options.outDir ?? process.env.SYNVELIS_PD_GATE_OUT ?? path.join("target", "pd-native-dock-gate"),
  );
  const workDir = path.resolve(
    root,
    options.workDir ?? path.join("target", "pd-native-dock-gate", "work"),
  );
  const l0Dir = path.join(workDir, "l0");
  const l1Dir = path.join(workDir, "l1");
  const logDir = path.join(workDir, "logs");
  mkdirSync(outDir, { recursive: true });
  resetEvidenceDirectories([l0Dir, l1Dir, logDir]);

  const identity = options.identity ?? {
    synvelis_sha: gitSha(root),
    ruviform_resolved_sha: ruviformResolvedSha(root),
  };
  const commands = [];
  if (!identity.synvelis_sha || !identity.ruviform_resolved_sha) {
    return failureResult(
      root,
      outDir,
      "current repository identity could not be established",
      commands,
      [
        `synvelis_sha=${JSON.stringify(identity.synvelis_sha)}`,
        `ruviform_resolved_sha=${JSON.stringify(identity.ruviform_resolved_sha)}`,
      ],
      identity,
    );
  }

  const executeStep = options.executeStep ?? executeStepWithLogs;
  const runStep = (name, command, args, extraEnv = {}) => {
    const result = executeStep({
      name,
      command,
      args,
      extraEnv,
      cwd: root,
      logDir,
    });
    commands.push(result);
    return result;
  };

  // Use the same compiler-artifact fixture environment as the ordinary
  // app lane. One locked build supplies both real ABI legs and keeps
  // the private runner copies alive until both legs return.
  const fixtureEnvironment = options.withFixtureEnvironment ?? withLockedFixtureEnvironment;
  let legFailure;
  try {
    legFailure = fixtureEnvironment(undefined, (fixtureEnv) => {
      if (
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
          { ...fixtureEnv, SYNVELIS_TIM03_REAL_ABI_JSONL_DIR: l0Dir },
        ).status !== 0
      ) {
        return "production L0 endpoint-boundary oracle failed";
      }

      if (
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
          { ...fixtureEnv, SYNVELIS_PLUGIN_DOCK_PROBE_DIR: l1Dir },
        ).status !== 0
      ) {
        return "production L1 same-instance docked-open oracle failed";
      }
      return null;
    });
  } catch (error) {
    return failureResult(
      root,
      outDir,
      "could not resolve locked test fixture/runner artifacts or execute the ABI legs",
      commands,
      [error instanceof Error ? error.message : String(error)],
      identity,
    );
  }
  if (legFailure !== null) {
    return failureResult(root, outDir, legFailure, commands, [], identity);
  }

  let entries;
  try {
    entries = [
      ...readCaseLines(l0Dir, "l0"),
      ...readCaseLines(l1Dir, "l1"),
    ];
  } catch (error) {
    return failureResult(
      root,
      outDir,
      "could not read blocker case evidence",
      commands,
      [error instanceof Error ? error.message : String(error)],
      identity,
    );
  }

  const validation = validateRowEntries(entries, { expectedRepoSha: identity.synvelis_sha });
  if (validation.problems.length > 0) {
    return failureResult(
      root,
      outDir,
      "current blocker case evidence did not match the expected unsupported blocker shape",
      commands,
      validation.problems,
      identity,
    );
  }

  const validEntries = entries.filter((entry) => entry.row !== null);
  validEntries.sort((left, right) => {
    const byCase = caseOrder(left.row) - caseOrder(right.row);
    return byCase === 0 ? String(left.row.case).localeCompare(String(right.row.case)) : byCase;
  });

  const header = {
    type: "run",
    schema: SCHEMA,
    run_id: RUN_ID,
    lane: LANE,
    created_utc: new Date().toISOString(),
    os: process.platform,
    arch: process.arch,
    repo: identity,
    purpose: "PD-01/PD-02 native-dock blocker gate; not a native-dock acceptance pass",
    row_provenance_contract: ROW_PROVENANCE_CONTRACT,
    artifact_identity_contract: ARTIFACT_IDENTITY_CONTRACT,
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
    ...validEntries.map((entry) => JSON.stringify(annotateRow(entry))),
  ].join("\n");
  const jsonlFile = path.join(outDir, "pd-01-02-native-dock-gate.jsonl");
  writeFileSync(jsonlFile, `${jsonl}\n`);

  const rowsByCase = validation.rowsByCase;
  const pd01L0 = requiredRow(rowsByCase, "l0", "production-l0-endpoint-vst3");
  const pd02L0 = requiredRow(rowsByCase, "l0", "production-l0-endpoint-clap");
  const pd01L1 = requiredRow(rowsByCase, "l1", "production-same-instance-vst3-test_editor");
  const pd02L1 = requiredRow(rowsByCase, "l1", "production-same-instance-clap-test_editor");
  const pd01 = derivePdCaseSummary(pd01L0, pd01L1);
  const pd02 = derivePdCaseSummary(pd02L0, pd02L1);
  const summary = {
    type: "summary",
    schema: SCHEMA,
    run_id: RUN_ID,
    lane: LANE,
    created_utc: new Date().toISOString(),
    repo: identity,
    row_provenance_contract: ROW_PROVENANCE_CONTRACT,
    artifact_identity_contract: ARTIFACT_IDENTITY_CONTRACT,
    execution: "pass",
    meaning_of_execution_pass:
      "the blocker oracle executed and verified the current unsupported blocker shape from fresh rows; PD-01/PD-02 Native Dock is not a pass",
    pd_native_dock: {
      "PD-01": pd01,
      "PD-02": pd02,
    },
    case_verdicts: {
      "PD-01": {
        production_l0_endpoint: pd01L0.verdict,
        production_l1_docked_open_test_editor: pd01L1.verdict,
      },
      "PD-02": {
        production_l0_endpoint: pd02L0.verdict,
        production_l1_docked_open_test_editor: pd02L1.verdict,
      },
    },
    first_failures: {
      production_l0: {
        vst3: pd01L0.detail ?? null,
        clap: pd02L0.detail ?? null,
      },
      production_l1_docked_open: {
        vst3: pd01L1.detail ?? null,
        clap: pd02L1.detail ?? null,
      },
    },
    output: {
      jsonl: relativeOutput(root, jsonlFile),
      summary: relativeOutput(root, path.join(outDir, "pd-01-02-native-dock-gate.summary.json")),
    },
  };
  writeSummary(root, outDir, summary);
  return { exitCode: 0, summary };
}

const invokedPath = process.argv[1] ? path.resolve(process.argv[1]) : null;
if (invokedPath === fileURLToPath(import.meta.url)) {
  const result = runPdNativeDockGate();
  process.stdout.write(`${JSON.stringify(result.summary)}\n`);
  process.exitCode = result.exitCode;
}
