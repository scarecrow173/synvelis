import assert from "node:assert/strict";
import test from "node:test";
import { assertTim04Evidence, cases, tim04CiEnvironment } from "./run-tim04-ci-counted.mjs";

function receipt(names) {
  return [...names.map(name => "test " + name + " ... ok"),
    "test result: ok. " + names.length + " passed; 0 failed; 0 ignored;"].join("\n");
}

test("exact TIM-04 real fixture selection and positive result", () => {
  assert.deepEqual(Object.values(cases).map(names => names.length), [5, 8, 2]);
  for (const [lane, names] of Object.entries(cases)) {
    assert.doesNotThrow(() => assertTim04Evidence(lane, receipt(names)));
    assert.throws(() => assertTim04Evidence(lane, receipt([])), /exactly/);
    assert.throws(() => assertTim04Evidence(lane, receipt([names[0], ...names.slice(0, -1)])), /exactly/);
    assert.throws(() => assertTim04Evidence(lane, receipt(names).replace("0 ignored", "1 ignored")), /exactly/);
  }
  assert.throws(() => assertTim04Evidence("tail_gate", receipt(cases.offline)), /unknown/);
});

test("protected lanes do not accept stale artifacts or write manual archive output", () => {
  assert.deepEqual(tim04CiEnvironment({
    SYNVELIS_TIM04_TEST_CLAP_PATH: "old",
    Synvelis_Tim04_Test_Vst3_Path: "old",
    SYNVELIS_TIM04_RUNNER: "old",
    SYNVELIS_TIM04_OFFLINE_EXPORT_L1_EVIDENCE_DIR: "archive",
    RUVIFORM_PLUGIN_DOCK_TEST_CLAP: "old",
    PATH: "locked",
  }), { PATH: "locked" });
});
