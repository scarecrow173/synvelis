// Negative-control mutation run for the PC-C4 binding oracle.
//
// The check intentionally makes a temporary in-place mutant of
// crates/synvelis-player/src/binding.rs, runs one focused oracle test, and
// restores the original bytes in `finally`. In-place mutation is deliberate:
// it reuses the locked build graph and proves that the real oracle binary
// rejects a false acceptance only because the admission checks are present.
// The mutant never remains as the verified source tree.

import { readFileSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";

const root = fileURLToPath(new URL("../", import.meta.url));
const bindingPath = resolve(root, "crates/synvelis-player/src/binding.rs");
const original = readFileSync(bindingPath, "utf8");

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

function tail(text, lines = 30) {
  return text.trim().split(/\r?\n/).slice(-lines);
}

if (!original.includes(graphCheck)) throw new Error("graph-generation admission check not found");
if (!original.includes(defunctCheck)) throw new Error("defunct-binding admission check not found");

const mutated = original.replace(graphCheck, "").replace(defunctCheck, "");
if (mutated === original) throw new Error("negative-control mutation did not change binding.rs");

let result;
let restoreError = null;
try {
  writeFileSync(bindingPath, mutated);
  const cargo = process.platform === "win32" ? "cargo.exe" : "cargo";
  result = spawnSync(cargo, [
    "test",
    "--locked",
    "-p",
    "synvelis-player",
    "--test",
    "pc_c4_binding",
    "pc_c4_02_typed_rejects_no_misdelivery",
    "--",
    "--exact",
    "--nocapture",
  ], {
    cwd: root,
    env: process.env,
    encoding: "utf8",
    timeout: 240_000,
    maxBuffer: 8 * 1024 * 1024,
  });
} finally {
  try {
    writeFileSync(bindingPath, original);
  } catch (error) {
    restoreError = error;
  }
}

if (restoreError) throw restoreError;
if (!result) throw new Error("negative-control cargo test did not start");
if (result.error) throw result.error;
if (result.status === 0) {
  console.error("negative control FAILED: the oracle still passed with graph-generation and defunct-record admission checks disabled");
  process.exit(1);
}
if (result.status == null) {
  console.error("negative control inconclusive: cargo test did not exit normally");
  process.exit(2);
}

const evidence = {
  schema: "pc-c4-binding-negative-control/v1",
  mutation: {
    file: "crates/synvelis-player/src/binding.rs",
    disabled_checks: [
      "BindingError::GraphGeneration mismatch rejection",
      "BindingError::BindingDefunct recorded-binding equality backstop",
    ],
    restored_after_run: true,
  },
  oracle: {
    command: "cargo test --locked -p synvelis-player --test pc_c4_binding pc_c4_02_typed_rejects_no_misdelivery -- --exact --nocapture",
    expected: "nonzero test failure when false acceptance is possible",
    observed_exit_status: result.status,
    false_acceptance_detected: true,
  },
  stderr_tail: tail(result.stderr ?? ""),
  stdout_tail: tail(result.stdout ?? ""),
};
console.log("pc-c4-binding-negative-control " + JSON.stringify(evidence));
