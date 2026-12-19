import assert from "node:assert/strict";
import { test } from "node:test";
import { runFixtureTest } from "./run-fixture-test.mjs";

const rev = "1fd369a" + "b".repeat(33);
const repo = "git+https://github.com/scarecrow173/ruviform.git#";
const lock = 'source = "' + repo + rev + '"\n';
const vst = "RUVIFORM_PLUGIN_DOCK_TEST_VST3";
const clap = "RUVIFORM_PLUGIN_DOCK_TEST_CLAP";
const timVst = "SYNVELIS_TIM03_REAL_ABI_VST3";
const timClap = "SYNVELIS_TIM03_REAL_ABI_CLAP";
const regVst = "SYNVELIS_PLUGIN_REGISTRY_VST3";
const regClap = "SYNVELIS_PLUGIN_REGISTRY_CLAP";
const runVst = "SYNVELIS_TIM03_L1_VST3_RUNNER";
const runClap = "SYNVELIS_TIM03_L1_CLAP_RUNNER";

function fixture(format, short = rev.slice(0, 7), prefix = "/build dir/custom/hash/out/") {
  const name = "ruviform_plugin_test_" + format;
  const cargoName = name.replaceAll("_", "-");
  const fileName = process.platform === "win32" ? name + ".dll"
    : "lib" + name + (process.platform === "darwin" ? ".dylib" : ".so");
  const artifact = prefix + fileName;
  return {
    artifact,
    message: {
      package_id: repo + cargoName + "@0.1.0",
      target: {
        name, crate_types: ["rlib", "cdylib"],
        src_path: "/cargo/git/checkouts/ruviform-a01c8/" + short + "/crates/" + cargoName + "/src/lib.rs",
      },
      filenames: [artifact],
    },
  };
}

function runner(format) {
  const targetName = "synvelis-plugin-test-" + format + "-l1-runner";
  const exe = "/build dir/runner/" + targetName + (process.platform === "win32" ? ".exe" : "");
  return {
    exe,
    message: {
      target: { name: targetName, kind: ["bin"] },
      executable: exe,
      filenames: [exe],
    },
  };
}

function messages() {
  return [fixture("vst3").message, fixture("clap").message, runner("vst3").message, runner("clap").message];
}

function files() {
  return [
    fixture("vst3").artifact, fixture("clap").artifact,
    runner("vst3").exe, runner("clap").exe,
  ];
}

function fakeCopy(paths) {
  return { dir: "/private", copies: new Map(paths.map((p) => [p, "/private/" + p.split(/[\/]/).pop()])) };
}

function privateExe(format) {
  return "/private/" + runner(format).exe.split(/[\/]/).pop();
}

test("workspace ci uses both locked fixtures and runners and runs the same Cargo test scope", () => {
  const calls = [];
  const env = { MISE_ENV: "ci", CUSTOM_VALUE: "keep" };
  runFixtureTest("workspace", "ci", {
    env,
    readLock: () => lock,
    buildFixtures: (args) => {
      calls.push(args);
      return messages();
    },
    isFile: (path) => files().includes(path),
    copyArtifacts: fakeCopy,
    runTest: (args, childEnv) => {
      calls.push(args, childEnv);
    },
  });
  assert.deepEqual(calls, [
    ["-p", "synvelis-plugin-test-l1-runner", "--profile", "ci"],
    ["test", "--locked", "--workspace", "--profile", "ci"],
    {
      ...env,
      [vst]: fixture("vst3").artifact, [timVst]: fixture("vst3").artifact, [regVst]: fixture("vst3").artifact,
      [clap]: fixture("clap").artifact, [timClap]: fixture("clap").artifact, [regClap]: fixture("clap").artifact,
      [runVst]: privateExe("vst3"), [runClap]: privateExe("clap"),
    },
  ]);
  assert.deepEqual(env, { MISE_ENV: "ci", CUSTOM_VALUE: "keep" });
});

test("default GPUI lane preserves explicit overrides and resolves only the missing artifacts", () => {
  const known = fixture("clap");
  const env = {
    [vst]: "", [timVst]: "explicit-tim03-vst3", [regVst]: "", [timClap]: "",
    [runVst]: "explicit-vst3-runner", [runClap]: "explicit-clap-runner",
  };
  runFixtureTest("app-gpui", undefined, {
    env,
    readLock: () => lock,
    buildFixtures: (args) => {
      assert.deepEqual(args, ["-p", "synvelis-plugin-test-l1-runner"]);
      return [known.message];
    },
    isFile: (path) => path === known.artifact,
    copyArtifacts: fakeCopy,
    runTest: (args, childEnv) => {
      assert.deepEqual(args, ["test", "--locked", "-p", "synvelis-app", "--features", "gpui-test"]);
      assert.deepEqual(childEnv, {
        ...env,
        [clap]: known.artifact, [regClap]: known.artifact,
      });
    },
  });
});

test("a missing alias must use a locked fixture, not the other suite's override", () => {
  const env = {
    [vst]: "", [timClap]: "explicit-tim03-clap",
    [runVst]: "explicit-vst3-runner", [runClap]: "explicit-clap-runner",
  };
  runFixtureTest("workspace", undefined, {
    env,
    readLock: () => lock,
    buildFixtures: (args) => {
      assert.deepEqual(args, ["-p", "synvelis-plugin-test-l1-runner"]);
      return messages();
    },
    isFile: (path) => files().includes(path),
    copyArtifacts: fakeCopy,
    runTest: (_args, childEnv) => {
      assert.deepEqual(childEnv, {
        ...env,
        [timVst]: fixture("vst3").artifact, [regVst]: fixture("vst3").artifact,
        [clap]: fixture("clap").artifact, [regClap]: fixture("clap").artifact,
      });
    },
  });
});

test("explicit runner overrides are preserved verbatim and never copied", () => {
  const env = {
    [vst]: "x", [timVst]: "x", [regVst]: "x", [clap]: "x", [timClap]: "x", [regClap]: "x",
    [runVst]: "explicit-vst3-runner", [runClap]: "explicit-clap-runner",
  };
  runFixtureTest("workspace", undefined, {
    env,
    readLock: () => assert.fail("lock read despite complete overrides"),
    buildFixtures: () => assert.fail("build despite complete overrides"),
    copyArtifacts: () => assert.fail("copy despite explicit runner overrides"),
    runTest: (_args, childEnv) => {
      assert.deepEqual(childEnv, env);
    },
  });
});

test("missing runners are resolved from the same locked build and privately copied", () => {
  const env = {
    [vst]: "x", [timVst]: "x", [regVst]: "x", [clap]: "x", [timClap]: "x", [regClap]: "x",
  };
  const copied = [];
  runFixtureTest("app", undefined, {
    env,
    readLock: () => lock,
    buildFixtures: (args) => {
      assert.deepEqual(args, ["-p", "synvelis-plugin-test-l1-runner"]);
      return messages();
    },
    isFile: (path) => files().includes(path),
    copyArtifacts: (paths) => {
      copied.push(paths);
      return fakeCopy(paths);
    },
    runTest: (args, childEnv) => {
      assert.deepEqual(args, ["test", "--locked", "-p", "synvelis-app"]);
      assert.equal(childEnv[runVst], privateExe("vst3"));
      assert.equal(childEnv[runClap], privateExe("clap"));
    },
  });
  assert.deepEqual(copied, [[runner("vst3").exe, runner("clap").exe]]);
});

test("no test subprocess is launched for missing, ambiguous, stale or absent fixture output", () => {
  const v = fixture("vst3");
  const c = fixture("clap");
  const stale = fixture("clap", "f55f111");
  for (const [msgs, isFile] of [
    [[v.message, runner("vst3").message, runner("clap").message], () => true],
    [[v.message, v.message, c.message, runner("vst3").message, runner("clap").message], () => true],
    [[v.message, stale.message, runner("vst3").message, runner("clap").message], () => true],
    [[v.message, c.message, runner("vst3").message, runner("clap").message], () => false],
    [[v.message, c.message], () => true],
    [[v.message, c.message, runner("vst3").message, runner("vst3").message, runner("clap").message], () => true],
  ]) {
    let called = false;
    assert.throws(() => runFixtureTest("workspace", "ci", {
      env: {},
      readLock: () => lock,
      buildFixtures: () => msgs,
      isFile,
      copyArtifacts: fakeCopy,
      runTest: () => { called = true; },
    }), /locked fixture file|locked runner file|expected exactly one locked/u);
    assert.equal(called, false);
  }
});

test("invalid lane or profile is rejected before resolving artifacts", () => {
  const readLock = () => assert.fail("lock not read for invalid input");
  assert.throws(() => runFixtureTest("unknown", "ci", { readLock }), /expected workspace/u);
  assert.throws(() => runFixtureTest("workspace", "release", { readLock }), /expected default/u);
});
