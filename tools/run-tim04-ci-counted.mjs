// Hosted TIM-04 acceptance. Legacy manual task overrides stay supported by
// run-tim04.mjs, but never contribute to this protected evidence lane.
import { spawnSync } from "node:child_process";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { lockedEnv } from "./run-tim03-ci-counted.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
export const cases = Object.freeze({
  l1: Object.freeze([
    "l1_fault_projection_and_old_blob_protection",
    "l1_permission_fault_matrix_real_rfst",
    "l1_scan_lifecycle_and_capture_quality_matrix",
    "l1_stateful_offline_attestation",
    "l1_stateful_save_mutate_restore_save_roundtrip",
  ]),
  real: Object.freeze([
    "artifact_resolution_and_scan_surface_fail_closed",
    "capability_matrix_is_measured_for_real_test_plugins",
    "clap_fault_permission_state_contract",
    "clap_stateful_roundtrip_oracle",
    "corrupt_and_missing_blobs_restore_as_typed_failures",
    "vst3_distributed_stateful_roundtrip_oracle",
    "vst3_fault_permission_state_contract",
    "vst3_single_stateful_roundtrip_oracle",
  ]),
  offline: Object.freeze([
    "clap_stateful_full_export_matches_independent_pcm_oracle",
    "vst3_stateful_full_export_matches_independent_pcm_oracle",
  ]),
});

export function assertTim04Evidence(lane, stdout) {
  if (!Object.hasOwn(cases, lane)) throw new Error("unknown TIM-04 lane " + lane);
  const expected = cases[lane];
  const observed = [...stdout.matchAll(/^test ([a-z0-9_]+) \.\.\./gmu)].map(m => m[1]);
  const results = [...stdout.matchAll(/^test result: ok\. (\d+) passed; 0 failed; 0 ignored;/gmu)];
  if (results.length !== 1 || Number(results[0][1]) !== expected.length ||
      observed.length !== expected.length || new Set(observed).size !== expected.length ||
      !expected.every(name => observed.includes(name))) {
    throw new Error(lane + " did not emit exactly the protected TIM-04 case evidence");
  }
}

export function tim04CiEnvironment(env) {
  // The offline oracle asserts its independent PCM results without writing
  // an archive into the Git worktree. Keep the existing manual lane as-is.
  return Object.fromEntries(Object.entries(lockedEnv(env)).filter(([key]) =>
    !/^SYNVELIS_TIM04_(?:TEST_(?:CLAP|VST3)_PATH|RUNNER|OFFLINE_EXPORT_L1_EVIDENCE_DIR)$/u.test(key.toUpperCase())));
}

function execute() {
  for (const lane of Object.keys(cases)) {
    const result = spawnSync(process.execPath, ["tools/run-tim04.mjs", lane], {
      cwd: root, env: tim04CiEnvironment(process.env), encoding: "utf8",
      stdio: ["ignore", "pipe", "inherit"], maxBuffer: 32 * 1024 * 1024,
    });
    if (result.stdout) process.stdout.write(result.stdout);
    if (result.error) throw result.error;
    if (result.status !== 0) throw new Error(lane + " failed: " + (result.signal ?? result.status));
    assertTim04Evidence(lane, result.stdout);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.length !== 2) throw new Error("the counted TIM-04 lane does not accept test filters");
  execute();
}
