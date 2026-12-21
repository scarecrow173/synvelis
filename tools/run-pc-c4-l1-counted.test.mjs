import { test } from "node:test";
import { throws } from "node:assert/strict";
import { assertTestEvidence } from "./run-pc-c4-l1-counted.mjs";

const suite = "pc_c4_l1_real_abi_binding";
const clap = "test pc_c4_l1_clap_real_abi_binding ... fixture evidence\nok";
const vst3 = "test pc_c4_l1_vst3_real_abi_binding ... fixture evidence\nok";
const receipt = "test result: ok. 2 passed; 0 failed; 0 ignored;";
test("requires the intended CLAP and VST3 results and a single passing count", () => {
  assertTestEvidence([clap, vst3, receipt].join("\n"), suite);
  assertTestEvidence([vst3, clap, receipt].join("\r\n"), suite);
  for (const lines of [
    [], [receipt], [clap, clap, receipt], [clap, vst3],
    [clap, vst3, receipt, receipt], [clap, vst3, receipt.replace("0 ignored", "1 ignored")],
    [clap, vst3.replace("vst3", "other"), receipt],
  ]) throws(() => assertTestEvidence(lines.join("\n"), suite), /exact nonempty/);
});
