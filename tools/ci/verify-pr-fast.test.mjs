import assert from "node:assert/strict";
import { test } from "node:test";
import { planPrVerification, runPrVerification } from "./verify-pr-fast.mjs";

test("adaptive scope alone selects native and retains strict lints and actual product link", () => {
  const noGui = planPrVerification({mode: "adaptive", packages: ["mcp-poc"], profile: "ci"});
  assert.deepEqual(noGui.lint, ["clippy", "--locked", "-p", "mcp-poc", "--all-targets", "--profile", "ci", "--", "-D", "warnings"]);
  assert.deepEqual(noGui.nextest.args.slice(-2), ["-p", "mcp-poc"]);
  assert.equal(noGui.link, null);
  const gui = planPrVerification({mode: "adaptive", packages: ["synvelis-app", "synvelis-player"], profile: "ci"});
  assert.deepEqual(gui.link, ["build", "--locked", "-p", "synvelis-app", "--features", "native", "--bin", "synvelis-native", "--profile", "ci"]);
  assert.ok(gui.lint.includes("synvelis-app/native"));
  assert.ok(gui.nextest.needsFixtures);
});

test("full validation retains strict workspace checks, Nextest and the real LLD product link", () => {
  const plan = planPrVerification({mode: "full", profile: "ci"});
  assert.ok(plan.lint.includes("--workspace"));
  assert.ok(plan.lint.includes("synvelis-app/native"));
  assert.ok(plan.nextest.args.includes("--no-tests=fail"));
  assert.equal(plan.nextest.args.at(-1), "--workspace");
  assert.notEqual(plan.link, null);
  assert.throws(() => planPrVerification({mode: "mq-full"}), /unknown verification mode/);
});

test("ordinary full verification runs format, strict Clippy, Nextest and only the native link attestation", () => {
  const events = [];
  runPrVerification({ mode: "full", profile: "ci" }, {
    env: { MISE_ENV: "ci" }, checkLld: true,
    command(cmd, args) { events.push([cmd, args.slice(0, 2)]); },
    nextest() { events.push("nextest"); },
    attestNative(details) { assert.equal(details.checkLld, true); events.push("assert-link"); },
  });
  assert.deepEqual(events, [["mise", ["run", "fmt-check"]], ["cargo", ["clippy", "--locked"]],
    "nextest", ["cargo", ["build", "--locked"]], "assert-link"]);
});
