import { test } from "node:test";
import { equal, throws } from "node:assert/strict";
import { assertFixtureCheckout, assertNonEmptyCases, resolveArtifact } from "./run-plugin-tail-current-lock.mjs";

const rev = "a".repeat(40);
test("reject stale or dirty Ruviform fixture roots", () => {
  assertFixtureCheckout(rev, rev + "\n", "");
  throws(() => assertFixtureCheckout(rev, "b".repeat(40), ""), /exactly match/);
  throws(() => assertFixtureCheckout(rev, rev, " M Cargo.lock"), /must be clean/);
});
test("resolve only the exact manifest and native artifact kind", () => {
  const manifest = "/exact/crates/ruviform-plugin-test-clap/Cargo.toml";
  const artifact = {
    reason: "compiler-artifact", manifest_path: manifest,
    target: { name: "ruviform_plugin_test_clap", crate_types: ["cdylib", "rlib"] },
    filenames: ["/fresh/libruviform_plugin_test_clap.rlib", "/fresh/libruviform_plugin_test_clap.so"],
  };
  equal(resolveArtifact([{ ...artifact, manifest_path: "/other/Cargo.toml" }, artifact], manifest, "clap", "fixture"),
    "/fresh/libruviform_plugin_test_clap.so");
  throws(() => resolveArtifact([artifact, artifact], manifest, "clap", "fixture"), /got 2/);
  throws(() => resolveArtifact([artifact], manifest, "vst3", "fixture"), /got 0/);
  const executable = "/private/ruviform-plugin-vst3-artifact-runner";
  const runner = { reason: "compiler-artifact", manifest_path: "/vst3/Cargo.toml",
    target: { name: "ruviform-plugin-vst3-artifact-runner", kind: ["bin"] }, executable };
  equal(resolveArtifact([runner], runner.manifest_path, "vst3", "runner"), executable);
  throws(() => resolveArtifact([{ ...runner, executable: null }], runner.manifest_path, "vst3", "runner"), /got 0/);
});
test("reject empty, partial and ambiguous selections", () => {
  const first = "stateful_vst3_revalidates_zero_only_for_the_same_live_unchanged_binding: test";
  const second = "equal_numeric_bindings_in_different_hosts_do_not_share_evidence: test";
  const reconnect = "reused_slot_after_vst3_reconnect_rejects_the_retired_tail_proof: test";
  assertNonEmptyCases([first, second, reconnect].join("\n"), "plugin_tail_l1");
  throws(() => assertNonEmptyCases([first, second].join("\n"), "plugin_tail_l1"), /reused_slot_after_vst3_reconnect/);
  throws(() => assertNonEmptyCases("", "plugin_tail_l1"), /exactly one/);
  throws(() => assertNonEmptyCases(first, "plugin_tail_l1"), /equal_numeric_bindings/);
  throws(() => assertNonEmptyCases([first, first, second, reconnect].join("\n"), "plugin_tail_l1"), /exactly one/);
});
