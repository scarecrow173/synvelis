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

test("workspace ci uses both locked fixtures and runs the same Cargo test scope", () => {
  const known = [fixture("vst3"), fixture("clap")];
  const calls = [];
  const env = { MISE_ENV: "ci", CUSTOM_VALUE: "keep" };
  runFixtureTest("workspace", "ci", {
    env,
    readLock: () => lock,
    buildFixtures: (args) => {
      calls.push(args);
      return known.map((entry) => entry.message);
    },
    isFile: (path) => known.some((entry) => path === entry.artifact),
    runTest: (args, childEnv) => {
      calls.push(args, childEnv);
    },
  });
  assert.deepEqual(calls, [
    ["-p", "ruviform-plugin-test-vst3", "-p", "ruviform-plugin-test-clap", "--profile", "ci"],
    ["test", "--locked", "--workspace", "--profile", "ci"],
    {
      ...env,
      [vst]: known[0].artifact, [timVst]: known[0].artifact, [regVst]: known[0].artifact,
      [clap]: known[1].artifact, [timClap]: known[1].artifact, [regClap]: known[1].artifact,
    },
  ]);
  assert.deepEqual(env, { MISE_ENV: "ci", CUSTOM_VALUE: "keep" });
});

test("default GPUI lane preserves explicit overrides and builds only the missing format", () => {
  const known = fixture("clap");
  const env = { [vst]: "", [timVst]: "explicit-tim03-vst3", [regVst]: "", [timClap]: "" };
  runFixtureTest("app-gpui", undefined, {
    env,
    readLock: () => lock,
    buildFixtures: (args) => {
      assert.deepEqual(args, ["-p", "ruviform-plugin-test-clap"]);
      return [known.message];
    },
    isFile: (path) => path === known.artifact,
    runTest: (args, childEnv) => {
      assert.deepEqual(args, ["test", "--locked", "-p", "synvelis-app", "--features", "gpui-test"]);
      assert.deepEqual(childEnv, { ...env, [clap]: known.artifact, [regClap]: known.artifact });
    },
  });
});

test("a missing alias must use a locked fixture, not the other suite's override", () => {
  const known = [fixture("vst3"), fixture("clap")];
  const env = { [vst]: "", [timClap]: "explicit-tim03-clap" };
  runFixtureTest("workspace", undefined, {
    env,
    readLock: () => lock,
    buildFixtures: (args) => {
      assert.deepEqual(args, ["-p", "ruviform-plugin-test-vst3", "-p", "ruviform-plugin-test-clap"]);
      return known.map((entry) => entry.message);
    },
    isFile: (path) => known.some((entry) => path === entry.artifact),
    runTest: (_args, childEnv) => {
      assert.deepEqual(childEnv, { ...env, [timVst]: known[0].artifact, [regVst]: known[0].artifact, [clap]: known[1].artifact, [regClap]: known[1].artifact });
    },
  });
});

test("no test subprocess is launched for missing, ambiguous, stale or absent fixture output", () => {
  const v = fixture("vst3");
  const c = fixture("clap");
  const stale = fixture("clap", "f55f111");
  for (const [messages, isFile] of [
    [[v.message], () => true],
    [[v.message, v.message, c.message], () => true],
    [[v.message, stale.message], () => true],
    [[v.message, c.message], () => false],
  ]) {
    let called = false;
    assert.throws(() => runFixtureTest("workspace", "ci", {
      env: {},
      readLock: () => lock,
      buildFixtures: () => messages,
      isFile,
      runTest: () => { called = true; },
    }), /locked fixture file|expected exactly one locked/u);
    assert.equal(called, false);
  }
});

test("invalid lane or profile is rejected before resolving artifacts", () => {
  const readLock = () => assert.fail("lock not read for invalid input");
  assert.throws(() => runFixtureTest("unknown", "ci", { readLock }), /expected workspace/u);
  assert.throws(() => runFixtureTest("workspace", "release", { readLock }), /expected default/u);
});
