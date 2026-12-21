import assert from "node:assert/strict";
import { test } from "node:test";
import { countSelectedScenarioTests, planPrVerification, runPrVerification } from "./verify-pr-fast.mjs";

test("adaptive scope alone selects native and retains strict lints and actual product link", () => {
  const noGui = planPrVerification({mode: "adaptive", packages: ["mcp-poc"], profile: "ci"});
  assert.deepEqual(noGui.lint, ["clippy", "--locked", "-p", "mcp-poc", "--all-targets", "--profile", "ci", "--", "-D", "warnings"]);
  assert.deepEqual(noGui.nextest.args.slice(-2), ["-p", "mcp-poc"]);
  assert.equal(noGui.link, null);
  const gui = planPrVerification({mode: "adaptive", packages: ["synvelis-app", "synvelis-player"], profile: "ci"});
  assert.deepEqual(gui.link, ["build", "--locked", "-p", "synvelis-app", "--features", "native", "--bin", "synvelis-native", "--profile", "ci"]);
  assert.ok(gui.lint.includes("synvelis-app/native"));
  assert.ok(gui.nextest.needsFixtures);
  assert.equal(gui.gpuiList, null);
});

test("full/mq maintain workspace/native; mq adds separated GPUI feature and exact scenario selection", () => {
  for (const mode of ["full", "mq-full"]) {
    const plan = planPrVerification({mode, profile: "ci"});
    assert.ok(plan.lint.includes("--workspace"));
    assert.ok(plan.lint.includes("synvelis-app/native"));
    assert.ok(plan.nextest.args.includes("--no-tests=fail"));
    assert.equal(plan.nextest.args.at(-1), "--workspace");
    assert.notEqual(plan.link, null);
    if (mode === "full") assert.equal(plan.gpuiList, null);
    else {
      assert.deepEqual(plan.gpuiList.slice(-7), ["gpui-test", "--profile", "ci", "--test", "scenario_gpui", "--", "--list"]);
      assert.deepEqual(plan.gpuiTest, ["run", "test-app-gpui"]);
    }
  }
  assert.equal(countSelectedScenarioTests("0 tests, 0 benchmarks\n"), 0);
  assert.equal(countSelectedScenarioTests("test_demo::run: test\r\nothers: benchmark\r\n"), 1);
});

test("MQ exact order and zero considered a test failure, not an empty pass", () => {
  const events = [];
  let list = "0 tests, 0 benchmarks\n";
  const injected = {
    env: { MISE_ENV: "ci" }, checkLld: true,
    command(cmd, args, flags) { events.push([cmd, args.slice(0, 2)]); if (flags.capture) return list; },
    nextest() { events.push("nextest"); },
    attestNative(details) { assert.equal(details.checkLld, true); events.push("assert-link"); },
  };
  const inputs = { mode: "mq-full", profile: "ci" };
  assert.throws(() => runPrVerification(inputs, injected), /selection is empty/);
  assert.deepEqual(events, [["mise", ["run", "fmt-check"]], ["cargo", ["clippy", "--locked"]],
    "nextest", ["cargo", ["build", "--locked"]], "assert-link", ["cargo", ["test", "--locked"]]]);
  list = "startup_closed_backend_is_not_available: test\n";
  events.length = 0;
  runPrVerification(inputs, injected);
  assert.deepEqual(events.at(-1), ["mise", ["run", "test-app-gpui"]]);
});
