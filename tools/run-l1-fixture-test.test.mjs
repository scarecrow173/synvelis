import assert from "node:assert/strict";
import { test } from "node:test";
import { runL1Test, runnerPath } from "./run-l1-fixture-test.mjs";

const rev = "05de5ba" + "c".repeat(33);
const repo = "git+https://github.com/scarecrow173/ruviform.git#";
const lock = 'source = "' + repo + rev + '"\n';
const fixtureEnv = {
  vst3: ["RUVIFORM_PLUGIN_DOCK_TEST_VST3", "SYNVELIS_TIM03_REAL_ABI_VST3"],
  clap: ["RUVIFORM_PLUGIN_DOCK_TEST_CLAP", "SYNVELIS_TIM03_REAL_ABI_CLAP"],
};
const runnerEnv = {
  vst3: "SYNVELIS_TIM03_L1_VST3_RUNNER",
  clap: "SYNVELIS_TIM03_L1_CLAP_RUNNER",
};

function fixture(format) {
  const name = "ruviform_plugin_test_" + format;
  const cargoName = name.replaceAll("_", "-");
  const fileName = process.platform === "win32" ? name + ".dll"
    : "lib" + name + (process.platform === "darwin" ? ".dylib" : ".so");
  const artifact = "/build dir/custom/hash/out/" + fileName;
  return {
    artifact,
    message: {
      package_id: repo + cargoName + "@0.1.0",
      target: {
        name, crate_types: ["rlib", "cdylib"],
        src_path: "/cargo/git/checkouts/ruviform-a01c8/" + rev.slice(0, 7) + "/crates/" + cargoName + "/src/lib.rs",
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

function fakeCopy(paths) {
  return { dir: "/private", copies: new Map(paths.map((p) => [p, "/private/" + p.split(/[\/]/).pop()])) };
}

function privateExe(format) {
  return "/private/" + runner(format).exe.split(/[\/]/).pop();
}

function files() {
  return [
    fixture("vst3").artifact, fixture("clap").artifact,
    runner("vst3").exe, runner("clap").exe,
  ];
}

test("one locked build supplies both fixtures and both runners", () => {
  const calls = [];
  const env = { CUSTOM: "keep" };
  runL1Test(["-p", "synvelis-app", "--test", "tim03_l1_process_oracle"], {
    env,
    readLock: () => lock,
    buildRunner: (args) => {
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
    ["-p", "synvelis-plugin-test-l1-runner"],
    ["test", "--locked", "-p", "synvelis-app", "--test", "tim03_l1_process_oracle"],
    {
      ...env,
      RUVIFORM_PLUGIN_DOCK_TEST_VST3: fixture("vst3").artifact,
      SYNVELIS_TIM03_REAL_ABI_VST3: fixture("vst3").artifact,
      SYNVELIS_PLUGIN_REGISTRY_VST3: fixture("vst3").artifact,
      RUVIFORM_PLUGIN_DOCK_TEST_CLAP: fixture("clap").artifact,
      SYNVELIS_TIM03_REAL_ABI_CLAP: fixture("clap").artifact,
      SYNVELIS_PLUGIN_REGISTRY_CLAP: fixture("clap").artifact,
      SYNVELIS_TIM03_L1_VST3_RUNNER: privateExe("vst3"),
      SYNVELIS_TIM03_L1_CLAP_RUNNER: privateExe("clap"),
    },
  ]);
  assert.deepEqual(env, { CUSTOM: "keep" });
});

test("explicit overrides are preserved verbatim and no build runs when all are set", () => {
  const env = {
    [fixtureEnv.vst3[0]]: "explicit-vst3", [fixtureEnv.vst3[1]]: "explicit-vst3",
    SYNVELIS_PLUGIN_REGISTRY_VST3: "explicit-vst3",
    [fixtureEnv.clap[0]]: "explicit-clap", [fixtureEnv.clap[1]]: "explicit-clap",
    SYNVELIS_PLUGIN_REGISTRY_CLAP: "explicit-clap",
    [runnerEnv.vst3]: "explicit-vst3-runner", [runnerEnv.clap]: "explicit-clap-runner",
  };
  runL1Test(["-p", "synvelis-app"], {
    env,
    readLock: () => assert.fail("lock read despite complete overrides"),
    buildRunner: () => assert.fail("build despite complete overrides"),
    runTest: (args, childEnv) => {
      assert.deepEqual(childEnv, env);
    },
  });
});

test("no test subprocess is launched for ambiguous or missing artifacts", () => {
  for (const msgs of [
    messages().filter((m) => m.target.name !== "synvelis-plugin-test-clap-l1-runner"),
    [...messages(), runner("clap").message],
    [runner("vst3").message, runner("clap").message],
  ]) {
    let called = false;
    assert.throws(() => runL1Test(["-p", "synvelis-app"], {
      env: {},
      readLock: () => lock,
      buildRunner: () => msgs,
      isFile: () => true,
      copyArtifacts: fakeCopy,
      runTest: () => { called = true; },
    }), /expected exactly one locked/u);
    assert.equal(called, false);
  }
});

test("runnerPath rejects non-binaries and missing executables", () => {
  const good = runner("vst3").message;
  assert.equal(runnerPath([good], "synvelis-plugin-test-vst3-l1-runner"), runner("vst3").exe);
  assert.throws(() => runnerPath([{ target: { name: "synvelis-plugin-test-vst3-l1-runner", kind: ["lib"] }, executable: "x" }], "synvelis-plugin-test-vst3-l1-runner"), /expected exactly one/u);
  assert.throws(() => runL1Test([], { env: {} }), /expected cargo test arguments/u);
});
