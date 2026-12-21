import assert from "node:assert/strict";
import test from "node:test";
import { assertEvidence, expected, lockedEnv } from "./run-tim03-ci-counted.mjs";

const receipt = count => "test result: ok. " + count + " passed; 0 failed; 0 ignored;";

test("all fourteen protected TIM-03 tasks require the exact nonempty matrix", () => {
  assert.equal(Object.keys(expected).length, 14);
  for (const [task, counts] of Object.entries(expected)) {
    assert.doesNotThrow(() => assertEvidence(task, counts.map(receipt).join("\n")));
    assert.throws(() => assertEvidence(task, ""), /nonempty/);
    assert.throws(() => assertEvidence(task, [...counts, 0].map(receipt).join("\n")), /nonempty/);
  }
  assert.throws(() => assertEvidence("frame-indexed-shape-probe-vst3", receipt(1)), /unknown/);
});

test("reject failed or skipped receipts even when positive counts match", () => {
  assert.throws(() => assertEvidence("l1", receipt(2).replace("0 ignored", "1 ignored")), /nonempty/);
  assert.throws(() => assertEvidence("l1", receipt(2).replace("ok.", "FAILED.")), /nonempty/);
});

test("override paths cannot become protected evidence", () => {
  assert.deepEqual(lockedEnv({
    Synvelis_Tim03_L1_Clap_Runner: "old",
    SYNVELIS_TIM03_L1_PLUGIN_DIR: "old",
    SYNVELIS_TIM03_REAL_ABI_CLAP: "old",
    SYNVELIS_PLUGIN_REGISTRY_VST3: "old",
    RUVIFORM_PLUGIN_DOCK_TEST_VST3: "old",
    PATH: "current",
  }), { PATH: "current" });
});
