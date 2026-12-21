// Existing PC-C4 native scenarios, as one counted CI lane. Manual mise tasks
// remain unchanged and can still select individual cases.
import { spawnSync } from "node:child_process";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { runL1Test } from "./run-l1-fixture-test.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const cases = Object.freeze({
  pc_c4_l1_real_abi_binding: [
    "pc_c4_l1_clap_real_abi_binding", "pc_c4_l1_vst3_real_abi_binding",
  ],
  pc_c4_l1_typed_rejects: [
    "pc_c4_l1_clap_typed_rejects", "pc_c4_l1_vst3_typed_rejects",
  ],
  pc_c4_l1_rt_contract: [
    "rt_pc_c4_l1_clap_allocation_free_nonblocking_contract",
    "rt_pc_c4_l1_vst3_allocation_free_nonblocking_contract",
  ],
  pc_c4_l1_transport_binding: [
    "pc_c4_l1_clap_reconnect_async_output_report_gate",
    "pc_c4_l1_clap_reconnect_binding", "pc_c4_l1_clap_transport_binding",
    "pc_c4_l1_vst3_reconnect_binding", "pc_c4_l1_vst3_transport_binding",
  ],
});

export function assertTestEvidence(stdout, target) {
  const required = cases[target];
  if (!required) throw new Error("unknown PC-C4 suite " + target);
  const observed = [...stdout.matchAll(/^test ([a-z_0-9]+) \.\.\./gmu)].map((m) => m[1]);
  const totals = [...stdout.matchAll(/^test result: ok\. (\d+) passed; 0 failed; 0 ignored;/gmu)];
  if (totals.length !== 1 || Number(totals[0][1]) !== required.length ||
      observed.length !== required.length || required.some((name) =>
        observed.filter((value) => value === name).length !== 1)) {
    throw new Error(target + " did not emit the exact nonempty CLAP and VST3 case evidence");
  }
}

function execute() {
  // Resolve both locked artifact formats once and reuse exactly those bytes for
  // the four test processes. Do not trust previously staged external overrides.
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) =>
    !/^(RUVIFORM_PLUGIN_DOCK_TEST_|SYNVELIS_(?:TIM03_L1_|TIM03_REAL_ABI_|PLUGIN_REGISTRY_))(?:CLAP|VST3)$/u.test(
      process.platform === "win32" ? key.toUpperCase() : key,
    )));
  runL1Test(["-p", "synvelis-app"], { env, runTest: (_, fixtures) => {
    for (const suite of Object.keys(cases)) {
      const result = spawnSync("cargo", ["test", "--locked", "-p", "synvelis-app", "--test", suite,
        "--", "--ignored", "--test-threads=1", "--nocapture"], {
        cwd: root, env: fixtures, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"],
        maxBuffer: 32 * 1024 * 1024,
      });
      if (result.stdout) process.stdout.write(result.stdout);
      if (result.error) throw result.error;
      if (result.status !== 0) throw new Error(suite + " failed: " + (result.signal ?? result.status));
      assertTestEvidence(result.stdout, suite);
    }
  } });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.length !== 2) throw new Error("the counted PC-C4 lane does not accept test filters");
  execute();
}
