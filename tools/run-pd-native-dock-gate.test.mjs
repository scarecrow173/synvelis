// node --test tools/run-pd-native-dock-gate.test.mjs
// synvelis#939: deterministic negative controls for the PD-01/PD-02
// blocker-gate oracle. The injected step runner reproduces the observable
// contract of the cargo legs — command status plus JSONL rows — without
// rebuilding the plugin fixtures for every control.

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import {
  ARTIFACT_IDENTITY_CONTRACT,
  runPdNativeDockGate,
  SCHEMA,
} from "./run-pd-native-dock-gate.mjs";
import { mkdtempTestTmp } from "./test-tmp.mjs";

const SYNVELIS_SHA = "0".repeat(40);
const RUVIFORM_SHA = "1".repeat(40);
const IDENTITY = {
  synvelis_sha: SYNVELIS_SHA,
  ruviform_resolved_sha: RUVIFORM_SHA,
};

const L0_AXES = {
  production_load: "pass",
  same_instance_routing: "unsupported",
  mixer_operation: "notrun",
  child_hwnd: "notrun",
  pixels: "notrun",
  focus_input: "notrun",
  project_rt_noninterference: "notrun",
};

const L1_AXES = {
  production_load: "pass",
  same_instance_routing: "pass",
  docked_open: "unsupported",
  mixer_operation: "notrun",
  child_hwnd: "notrun",
  pixels: "notrun",
  focus_input: "notrun",
  project_rt_noninterference: "notrun",
};

const PLUGIN_IDS = {
  "vst3-test_gain": "218a4f6d7c3b059ef1a24c68b9d37e51",
  "clap-test_gain": "org.ruviform-test.clap-test-gain",
  "vst3-test_editor": "624c8a3f1e9d057ba6f348d9c2e75b81",
  "clap-test_editor": "org.ruviform-test.clap-test-editor",
};

function artifactPath(format) {
  return `G:\\fixture\\ruviform_plugin_test_${format}.dll`;
}

function artifactSha256(format) {
  return (format === "vst3" ? "a" : "b").repeat(64);
}

function pluginIdentity(format, pluginName) {
  return {
    id: PLUGIN_IDS[`${format}-${pluginName}`],
    name: pluginName,
    vendor: "Ruviform Test",
    version: "0.0.0",
  };
}

function environment() {
  return {
    os: "windows",
    arch: "x86_64",
    environment_kind: "test",
    repo_sha: SYNVELIS_SHA,
  };
}

function l0Row(format, pdCase) {
  const identity = pluginIdentity(format, "test_gain");
  return {
    type: "case",
    run_id: "sv176-pd-native-dock-gate",
    scenario: "sv176.pd-native-dock-gate",
    case: `production-l0-endpoint-${format}`,
    pd_case: pdCase,
    driver: "synvelis-app+production-l0",
    verdict: "unsupported",
    detail: "production L0 endpoint is unavailable",
    observed: {
      pd_axes: { ...L0_AXES },
      native_dock_pass: false,
      plugin_artifact: {
        path: artifactPath(format),
        sha256: artifactSha256(format),
        plugin_id: identity.id,
        name: identity.name,
        vendor: identity.vendor,
        version: identity.version,
      },
    },
    environment: environment(),
  };
}

function l1Row(format, pluginName, pdCase = null) {
  const identity = pluginIdentity(format, pluginName);
  const observed = {
    pd_axes: { ...L1_AXES },
    native_dock_pass: false,
    artifact: artifactPath(format),
    artifact_sha256: artifactSha256(format),
    descriptor: {
      id: identity.id,
      name: identity.name,
      vendor: identity.vendor,
      version: identity.version,
    },
  };
  if (pdCase !== null) {
    observed.pd_case = pdCase;
  }
  return {
    type: "case",
    run_id: "rf631-plugin-dock",
    scenario: "sv176-plugin-dock-probe",
    case: `production-same-instance-${format}-${pluginName}`,
    driver: "synvelis-app+production-l1",
    verdict: "unsupported",
    detail: "docked open stopped at upstream Unsupported",
    observed,
    environment: environment(),
  };
}

function currentRows() {
  return {
    l0: [l0Row("vst3", "PD-01"), l0Row("clap", "PD-02")],
    l1: [
      l1Row("vst3", "test_editor", "PD-01"),
      l1Row("clap", "test_editor", "PD-02"),
      l1Row("vst3", "test_gain"),
      l1Row("clap", "test_gain"),
    ],
    l0Raw: [],
    l1Raw: [],
  };
}

function writeRows(dir, rows, rawLines = []) {
  const files = new Map();
  for (const row of rows) {
    const file = `${row.case}.jsonl`;
    files.set(file, [...(files.get(file) ?? []), JSON.stringify(row)]);
  }
  if (rawLines.length > 0) {
    files.set("malformed.jsonl", rawLines);
  }
  for (const [file, lines] of files) {
    writeFileSync(path.join(dir, file), `${lines.join("\n")}\n`);
  }
}

function successfulStep(name) {
  return {
    name,
    command: "cargo",
    args: [],
    status: 0,
    signal: null,
    spawn_error: null,
    elapsed_ms: 1,
  };
}

function executeRows(rows) {
  return ({ name, extraEnv }) => {
    if (name === "production-l0-boundary") {
      writeRows(extraEnv.SYNVELIS_TIM03_REAL_ABI_JSONL_DIR, rows.l0, rows.l0Raw);
    }
    if (name === "production-l1-same-instance") {
      writeRows(extraEnv.SYNVELIS_PLUGIN_DOCK_PROBE_DIR, rows.l1, rows.l1Raw);
    }
    return successfulStep(name);
  };
}

const FIXTURE_ENV = Object.freeze({
  SYNVELIS_TIM03_REAL_ABI_VST3: "locked-vst3",
  SYNVELIS_TIM03_REAL_ABI_CLAP: "locked-clap",
  RUVIFORM_PLUGIN_DOCK_TEST_VST3: "locked-vst3",
  RUVIFORM_PLUGIN_DOCK_TEST_CLAP: "locked-clap",
  SYNVELIS_TIM03_L1_VST3_RUNNER: "locked-vst3-runner",
  SYNVELIS_TIM03_L1_CLAP_RUNNER: "locked-clap-runner",
});

function withGate(rows, options, body) {
  if (typeof options === "function") {
    body = options;
    options = {};
  }
  const root = mkdtempTestTmp("pd-gate-");
  try {
    const workDir = path.join(root, "work");
    options.prepareWorkDir?.(workDir);
    const outDir = path.join(root, "out");
    const calls = [];
    let scopes = 0;
    let fixtureActive = false;
    const result = runPdNativeDockGate({
      root,
      outDir,
      workDir,
      identity: IDENTITY,
      withFixtureEnvironment(profile, execute) {
        scopes += 1;
        assert.equal(profile, undefined);
        if (options.fixtureFailure) throw new Error("locked fixture unavailable");
        fixtureActive = true;
        try {
          return execute(FIXTURE_ENV);
        } finally {
          fixtureActive = false;
        }
      },
      executeStep(step) {
        assert.equal(fixtureActive, true, "ABI leg ran outside the fixture lifetime");
        calls.push(step);
        return executeRows(rows)(step);
      },
    });
    body({ root, workDir, outDir, result, calls, scopes, fixtureActive });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

describe("PD native-dock blocker gate hardening", () => {
  it("both locked ABI legs share one fixture lifetime and keep the exact test args", () => {
    withGate(currentRows(), ({ result, calls, scopes, fixtureActive, workDir }) => {
      assert.equal(result.exitCode, 0);
      assert.equal(scopes, 1);
      assert.equal(fixtureActive, false);
      assert.deepEqual(calls.map(({ name, command, args }) => ({ name, command, args })), [
        {
          name: "production-l0-boundary",
          command: "cargo",
          args: ["test", "--locked", "-p", "synvelis-app", "--test", "tim03_real_abi_process_oracle",
            "--", "--test-threads=1", "--nocapture"],
        },
        {
          name: "production-l1-same-instance",
          command: "cargo",
          args: ["test", "--locked", "-p", "synvelis-app", "--test", "plugin_dock_probe",
            "production_registry_", "--", "--test-threads=1", "--nocapture"],
        },
      ]);
      assert.deepEqual(calls[0].extraEnv, {
        ...FIXTURE_ENV,
        SYNVELIS_TIM03_REAL_ABI_JSONL_DIR: path.join(workDir, "l0"),
      });
      assert.deepEqual(calls[1].extraEnv, {
        ...FIXTURE_ENV,
        SYNVELIS_PLUGIN_DOCK_PROBE_DIR: path.join(workDir, "l1"),
      });
    });
  });

  it("failed fixture resolution returns a failed gate without starting either ABI leg", () => {
    withGate(currentRows(), { fixtureFailure: true }, ({ result, calls, scopes, fixtureActive }) => {
      assert.equal(result.exitCode, 1);
      assert.equal(result.summary.execution, "fail");
      assert.equal(scopes, 1);
      assert.equal(fixtureActive, false);
      assert.deepEqual(calls, []);
      assert.ok(result.summary.problems.some((problem) => problem.includes("locked fixture unavailable")));
    });
  });

  it("positive control accepts the current unsupported blocker shape without claiming a Native Dock pass", () => {
    withGate(currentRows(), ({ outDir, result }) => {
      assert.equal(result.exitCode, 0, JSON.stringify(result.summary.problems));
      assert.equal(result.summary.schema, SCHEMA);
      assert.equal(result.summary.execution, "pass");
      assert.equal(result.summary.pd_native_dock["PD-01"].verdict, "unsupported");
      assert.equal(result.summary.pd_native_dock["PD-02"].verdict, "unsupported");
      assert.equal(result.summary.pd_native_dock["PD-01"].native_dock_pass, false);
      assert.equal(result.summary.pd_native_dock["PD-01"].axes.same_instance_routing, "unsupported");
      assert.equal(result.summary.pd_native_dock["PD-01"].axes.docked_open, "unsupported");
      assert.match(
        result.summary.meaning_of_execution_pass,
        /not a pass|not a native-dock acceptance pass/i,
      );

      const lines = readFileSync(path.join(outDir, "pd-01-02-native-dock-gate.jsonl"), "utf8")
        .trim()
        .split("\n")
        .map((line) => JSON.parse(line));
      assert.equal(lines[0].row_provenance_contract.l0_direct.run_id, "sv176-pd-native-dock-gate");
      assert.equal(lines[0].row_provenance_contract.l1_nested_probe.run_id, "rf631-plugin-dock");
      assert.equal(
        lines[0].artifact_identity_contract.l1_nested_probe.plugin_id,
        ARTIFACT_IDENTITY_CONTRACT.l1_nested_probe.plugin_id,
      );
      const l1Line = lines.find((line) => line.case === "production-same-instance-vst3-test_editor");
      assert.equal(l1Line.pd_gate.gate_run_id, "sv176-pd-native-dock-gate");
      assert.equal(l1Line.pd_gate.row_run_id, "rf631-plugin-dock");
      assert.equal(l1Line.pd_gate.evidence_level, "l1_nested_probe");
    });
  });

  it("deletes pre-existing stale evidence directories before executing the current lane", () => {
    withGate(
      currentRows(),
      {
        prepareWorkDir(workDir) {
          const staleDir = path.join(workDir, "l0");
          mkdirSync(staleDir, { recursive: true });
          writeFileSync(path.join(staleDir, "stale.jsonl"), "{stale row\n");
        },
      },
      ({ workDir, result }) => {
        assert.equal(result.exitCode, 0, JSON.stringify(result.summary.problems));
        assert.equal(existsSync(path.join(workDir, "l0", "stale.jsonl")), false);
      },
    );
  });

  it("negative control rejects a stale or foreign provenance row", () => {
    const rows = currentRows();
    rows.l0[0].run_id = "stale-pd-gate-run";
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.equal(result.summary.execution, "fail");
      assert.ok(result.summary.problems.some((problem) => problem.includes("stale or foreign")));
    });
  });

  it("negative control rejects a required row ingested from the wrong source", () => {
    const rows = currentRows();
    const wrongSourceRow = {
      ...rows.l0[0],
      run_id: "rf631-plugin-dock",
      scenario: "sv176-plugin-dock-probe",
      driver: "synvelis-app+production-l1",
    };
    rows.l0 = rows.l0.filter((row) => row.case !== wrongSourceRow.case);
    rows.l1.push(wrongSourceRow);
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.ok(
        result.summary.problems.some(
          (problem) => problem.includes("wrong-source row") && problem.includes(wrongSourceRow.case),
        ),
      );
      assert.ok(
        result.summary.problems.some(
          (problem) => problem.includes(wrongSourceRow.case) && problem.includes("found 0"),
        ),
      );
    });
  });

  it("negative control rejects missing artifact identity in both row shapes", () => {
    const rows = currentRows();
    delete rows.l0[0].observed.plugin_artifact.sha256;
    delete rows.l1[0].observed.descriptor.id;
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.ok(
        result.summary.problems.some(
          (problem) =>
            problem.includes("artifact identity observed.plugin_artifact.sha256") &&
            problem.includes("missing or empty"),
        ),
      );
      assert.ok(
        result.summary.problems.some(
          (problem) =>
            problem.includes("artifact identity observed.descriptor.id") &&
            problem.includes("missing or empty"),
        ),
      );
    });
  });

  it("negative control rejects artifact/runner-missing evidence recorded as notrun", () => {
    const rows = currentRows();
    rows.l1[0].verdict = "notrun";
    rows.l1[0].detail = "test-only L1 runner unresolved";
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.ok(
        result.summary.problems.some(
          (problem) => problem.includes("production-same-instance-vst3-test_editor") && problem.includes("notrun"),
        ),
      );
    });
  });

  it("negative control rejects an unexpected pass row", () => {
    const rows = currentRows();
    rows.l0[0].verdict = "pass";
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.ok(result.summary.problems.some((problem) => problem.includes("unsupported blocker shape")));
    });
  });

  it("negative control rejects an unexpected pass even in a non-required blocker row", () => {
    const rows = currentRows();
    rows.l1.find((row) => row.case === "production-same-instance-vst3-test_gain").verdict = "pass";
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.ok(result.summary.problems.some((problem) => problem.includes("non-required blocker row")));
    });
  });

  it("negative control rejects malformed JSONL instead of crashing or ignoring it", () => {
    const rows = currentRows();
    rows.l0Raw = ["{not json"];
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.ok(result.summary.problems.some((problem) => problem.includes("malformed evidence row")));
    });
  });

  it("negative control requires exactly one current row for every required case", () => {
    const rows = currentRows();
    rows.l0.push({ ...rows.l0[0] });
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.ok(result.summary.problems.some((problem) => problem.includes("exactly one current row")));
    });
  });

  it("negative control rejects a missing required row", () => {
    const rows = currentRows();
    rows.l1 = rows.l1.filter((row) => row.case !== "production-same-instance-clap-test_editor");
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.ok(
        result.summary.problems.some(
          (problem) => problem.includes("production-same-instance-clap-test_editor") && problem.includes("found 0"),
        ),
      );
    });
  });

  it("negative control rejects native_dock_pass or blocker-axis drift", () => {
    const rows = currentRows();
    rows.l1[0].observed.native_dock_pass = true;
    rows.l1[0].observed.pd_axes.docked_open = "pass";
    withGate(rows, ({ result }) => {
      assert.equal(result.exitCode, 1);
      assert.ok(result.summary.problems.some((problem) => problem.includes("native_dock_pass true")));
      assert.ok(result.summary.problems.some((problem) => problem.includes("axis docked_open")));
    });
  });
});
