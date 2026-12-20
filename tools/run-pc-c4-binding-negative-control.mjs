// Negative-control mutation runs for the PC-C4 binding oracle.
//
// Each run disables exactly one admission check in
// crates/synvelis-player/src/binding.rs, runs the focused oracle test for
// that check, and restores the original bytes before the next run. A
// nonzero exit alone is never evidence: detection requires the target test
// failure row and the expected panic signature, so a compile failure or an
// unrelated test failure is inconclusive rather than a false positive.

import { readFileSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";

const root = fileURLToPath(new URL("../", import.meta.url));
const bindingPath = resolve(root, "crates/synvelis-player/src/binding.rs");
const originalRaw = readFileSync(bindingPath, "utf8");
const original = originalRaw.replace(/\r\n/g, "\n");

const graphCheck = `            if binding.graph_generation != self.graph_generation {
                return Err(BindingError::GraphGeneration {
                    expected: self.graph_generation,
                    actual: binding.graph_generation,
                });
            }
`;
const defunctCheck = `            if binding != recorded {
                return Err(BindingError::BindingDefunct);
            }
`;

const mutations = [
  {
    id: "graph-generation-typed-rejection",
    disabled_check: "BindingError::GraphGeneration mismatch rejection",
    needle: graphCheck,
    test: "pc_c4_02_typed_rejects_no_misdelivery",
    detection_kind: "typed_rejection_assertion",
    false_acceptance_expected: false,
    detection_meaning:
      "the graph pin's typed classification is independently detected; the still-present defunct equality backstop prevents delivery, so this run does not claim end-to-end false acceptance",
    stdout_signatures: [
      "test pc_c4_02_typed_rejects_no_misdelivery ... FAILED",
    ],
    stderr_signatures: [
      "assertion failed: matches!(err, BindingError::GraphGeneration { expected: 1, actual: 77 })",
    ],
  },
  {
    id: "defunct-record-backstop",
    disabled_check: "BindingError::BindingDefunct recorded-binding equality backstop",
    needle: defunctCheck,
    test: "pc_c4_04_dropped_attachment_binding_never_dispatches_on_equal_local_ids",
    detection_kind: "false_acceptance",
    false_acceptance_expected: true,
    detection_meaning:
      "the retired attachment write returned Ok(TransportPlan), so the oracle directly observed false acceptance when the equality backstop was absent",
    stdout_signatures: [
      "test pc_c4_04_dropped_attachment_binding_never_dispatches_on_equal_local_ids ... FAILED",
    ],
    stderr_signatures: [
      "retired attachment accepted or misclassified: Ok(TransportPlan",
    ],
  },
];

function tail(text, lines = 18) {
  return text.trim().split(/\r?\n/).slice(-lines);
}

function cargoArgs(test) {
  return [
    "test",
    "--locked",
    "-p",
    "synvelis-player",
    "--test",
    "pc_c4_binding",
    test,
    "--",
    "--exact",
    "--nocapture",
  ];
}

for (const mutation of mutations) {
  if (!original.includes(mutation.needle)) {
    throw new Error(`${mutation.id}: admission check not found in binding.rs`);
  }
}

function runMutation(mutation) {
  const mutated = original.replace(mutation.needle, "");
  if (mutated === original) throw new Error(`${mutation.id}: mutation did not change binding.rs`);
  if (mutated.includes(mutation.needle)) throw new Error(`${mutation.id}: admission check survived mutation`);

  let result;
  let restoreError = null;
  try {
    writeFileSync(bindingPath, mutated);
    const cargo = process.platform === "win32" ? "cargo.exe" : "cargo";
    result = spawnSync(cargo, cargoArgs(mutation.test), {
      cwd: root,
      env: process.env,
      encoding: "utf8",
      timeout: 240_000,
      maxBuffer: 8 * 1024 * 1024,
    });
  } finally {
    try {
      writeFileSync(bindingPath, originalRaw);
    } catch (error) {
      restoreError = error;
    }
  }
  if (restoreError) throw restoreError;
  if (!result) throw new Error(`${mutation.id}: cargo test did not start`);
  if (result.error) throw result.error;

  const stdout = result.stdout ?? "";
  const stderr = result.stderr ?? "";
  const compile_failure =
    stderr.includes("error: could not compile") || /error\[E\d+\]/.test(stderr);
  const stdout_signature_matches = mutation.stdout_signatures.map((signature) => ({
    signature,
    matched: stdout.includes(signature),
  }));
  const stderr_signature_matches = mutation.stderr_signatures.map((signature) => ({
    signature,
    matched: stderr.includes(signature),
  }));
  const test_failure_row_observed = stdout_signature_matches.every((entry) => entry.matched);
  const expected_panic_signature_observed = stderr_signature_matches.every((entry) => entry.matched);
  const mutation_detected =
    result.status !== 0 &&
    result.status != null &&
    !compile_failure &&
    test_failure_row_observed &&
    expected_panic_signature_observed;
  const false_acceptance_observed =
    mutation.false_acceptance_expected &&
    stderr.includes("retired attachment accepted or misclassified: Ok(TransportPlan");

  return {
    id: mutation.id,
    mutation: {
      file: "crates/synvelis-player/src/binding.rs",
      disabled_check: mutation.disabled_check,
      one_check_per_run: true,
      restored_after_run: true,
    },
    oracle: {
      command: `cargo ${cargoArgs(mutation.test).join(" ")}`,
      expected:
        "nonzero status plus the target test failure row and the mutation-specific panic signature; nonzero alone and compile failure are not detection",
      observed_exit_status: result.status,
      compile_failure,
      test_failure_row_observed,
      expected_panic_signature_observed,
      stdout_signature_matches,
      stderr_signature_matches,
      mutation_detected,
      detection_kind: mutation.detection_kind,
      detection_meaning: mutation.detection_meaning,
      false_acceptance_expected: mutation.false_acceptance_expected,
      false_acceptance_observed,
    },
    stderr_tail: tail(stderr),
    stdout_tail: tail(stdout),
  };
}

const runs = [];
try {
  for (const mutation of mutations) runs.push(runMutation(mutation));
} finally {
  writeFileSync(bindingPath, originalRaw);
}

const restored_bytes_verified = readFileSync(bindingPath, "utf8") === originalRaw;
const all_mutations_detected = runs.every((run) => run.oracle.mutation_detected);
const evidence = {
  schema: "pc-c4-binding-negative-control/v2",
  detection_policy:
    "each run removes exactly one check; detection requires a nonzero exit, the focused test failure row, and the expected panic signature, with compile failure explicitly excluded",
  restored_bytes_verified,
  all_mutations_detected,
  runs,
};
console.log("pc-c4-binding-negative-control " + JSON.stringify(evidence));

if (!restored_bytes_verified) {
  console.error("negative control FAILED: binding.rs bytes were not restored");
  process.exit(2);
}
if (!all_mutations_detected) {
  console.error("negative control FAILED: at least one admission-check mutation was not detected by its focused oracle");
  process.exit(1);
}
