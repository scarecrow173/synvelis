// Shared node-side fixture root helper honoring SYNVELIS_TEST_TMP, mirroring
// crates/synvelis-test-support for the node harnesses. Harnesses inherit the
// variable from the mise lane environment, so no per-lane wiring is needed
// beyond using this helper instead of os.tmpdir().
//
// Resolution contract (kept identical to the Rust helper):
// - set and non-empty: the value, resolved to an absolute path against the
//   process working directory when relative (under node --test that is the
//   invocation cwd — pass an absolute path; mise lanes normalize --test-tmp
//   before exporting). The root is created when missing.
// - set but empty: throws.
// - unset: os.tmpdir(), the historical destination.
import { mkdirSync, mkdtempSync } from "node:fs";
import os from "node:os";
import path from "node:path";

export const TEST_TMP_ENV = "SYNVELIS_TEST_TMP";

export function testTmpRoot() {
  const configured = process.env[TEST_TMP_ENV];
  if (configured === undefined) {
    return os.tmpdir();
  }
  if (configured === "") {
    throw new Error(`${TEST_TMP_ENV} must name a non-empty directory`);
  }
  const root = path.resolve(configured);
  mkdirSync(root, { recursive: true });
  return root;
}

// Drop-in replacement for mkdtempSync(join(tmpdir(), prefix)).
export function mkdtempTestTmp(prefix) {
  return mkdtempSync(path.join(testTmpRoot(), prefix));
}
