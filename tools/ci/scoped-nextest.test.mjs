import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { FIXTURE_PACKAGES, planScopedNextest, runScopedNextest } from "./scoped-nextest.mjs";

test("strict nextest uses Cargo CI profile, package arguments and nonempty execution", () => {
  assert.deepEqual(planScopedNextest({ mode: "adaptive", packages: ["synvelis-project"], profile: "ci" }), {
    args: ["nextest", "run", "--locked", "--no-tests=fail", "--cargo-profile", "ci", "-p", "synvelis-project"],
    needsFixtures: false,
  });
  assert.deepEqual(planScopedNextest({ mode: "full" }), {
    args: ["nextest", "run", "--locked", "--no-tests=fail", "--workspace"], needsFixtures: true,
  });
  assert.throws(() => planScopedNextest({ mode: "mq-full" }), /unknown verification mode/);
  for (const packages of [[], ["--workspace"], ["ok\nno"], ["ok;false"], ["foo", "foo"]]) {
    assert.throws(() => planScopedNextest({ mode: "adaptive", packages }), /requires distinct/);
  }
});

test("adaptive Nextest tracks every current implicit locked fixture package", () => {
  const rows = execFileSync("git", ["grep", "-l", "-E",
    "RUVIFORM_PLUGIN_DOCK_TEST_(VST3|CLAP)|SYNVELIS_TIM03_REAL_ABI|SYNVELIS_PLUGIN_REGISTRY_(CLAP|VST3)|SYNVELIS_TIM03_L1_", "--", "crates"], {
    encoding: "utf8",
  }).trim().split("\n");
  const callers = [...new Set(rows.map((path) => path.split("/")[1]))].sort();
  assert.deepEqual(callers, [...FIXTURE_PACKAGES].sort());
});

test("Nextest preserves the actual fixture environment for relevant crates only", () => {
  const profile = "ci";
  const env = { PATH: "/mock/bin" };
  const fullEnv = { ...env, SYNVELIS_PLUGIN_REGISTRY_VST3: "/mock/fixture.vst3" };
  const events = [];
  const deps = {
    env,
    provision(p, execute, d) {
      assert.equal(p, profile);
      assert.equal(d.env, env);
      events.push("fixture");
      return execute(fullEnv);
    },
    runTest(args, child) {
      events.push(["test", args.at(-1), child]);
      return 7;
    },
  };
  assert.equal(runScopedNextest({ mode: "adaptive", packages: ["synvelis-player"], profile }, deps), 7);
  assert.equal(runScopedNextest({ mode: "adaptive", packages: ["synvelis-project"], profile }, deps), 7);
  assert.deepEqual(events, ["fixture", ["test", "synvelis-player", fullEnv], ["test", "synvelis-project", env]]);
});
