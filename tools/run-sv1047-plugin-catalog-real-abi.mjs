// Issue #1047 real-ABI catalog lane. Build the exact locked RF fixture
// modules and generic scan-only artifact runners, measure their digests
// independently, then run only the controlled real-ABI tests. Mock catalog
// tests are separate evidence and are never substituted for this lane.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, copyFileSync, writeFileSync, statSync } from "node:fs";
import { basename, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build, fixturePath, lockedRevision, run } from "./run-tim04.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const out = resolve(root, "target", "sv1047-plugin-catalog-real-abi");
const evidence = resolve(root, "evidence", "sv1047");

function sha256(path) {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

function executable(messages, name, revision) {
  const matches = [];
  for (const msg of messages) {
    if (msg.reason !== "compiler-artifact" || msg.target.name !== name || !msg.executable) continue;
    if (!msg.package_id.startsWith("git+https://github.com/scarecrow173/ruviform.git#")) continue;
    const src = msg.target.src_path.replaceAll("\\", "/");
    const sha = src.match(/\/git\/checkouts\/ruviform-[0-9a-f]+\/([0-9a-f]{7,40})\/crates\//u)?.[1];
    if (!sha || !revision.startsWith(sha)) continue;
    matches.push(msg.executable);
  }
  if (matches.length !== 1) throw new Error("expected exactly one pinned " + name + "; got " + matches.length);
  return matches[0];
}

function copyNamed(path, dir) {
  mkdirSync(dir, { recursive: true });
  const copy = resolve(dir, basename(path));
  copyFileSync(path, copy);
  if (!statSync(copy).isFile()) throw new Error("failed to stage " + copy);
  return copy;
}

function parseMessages(stdout) {
  return stdout.split(/\r?\n/u).filter(Boolean).map((line) => JSON.parse(line));
}

function runCounted(args, env, expected, label) {
  const result = spawnSync("cargo", args, {
    cwd: root,
    env,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
    maxBuffer: 32 * 1024 * 1024,
  });
  if (result.error) throw result.error;
  process.stdout.write(result.stdout);
  if (result.status !== 0) {
    throw new Error(label + " cargo test failed: " + (result.signal ?? result.status));
  }
  const summaries = [...result.stdout.matchAll(/test result: ok\. (\d+) passed;/gu)];
  if (summaries.length !== 1) {
    throw new Error(label + " expected exactly one passing cargo test summary; got " + summaries.length);
  }
  const passed = Number(summaries[0][1]);
  if (passed !== expected) {
    throw new Error(label + " expected " + expected + " passed tests; got " + passed);
  }
  return passed;
}

function main() {
  const revision = lockedRevision(readFileSync(resolve(root, "Cargo.lock"), "utf8"));
  mkdirSync(out, { recursive: true });
  mkdirSync(evidence, { recursive: true });

  const fixtureMessages = build(["-p", "ruviform-plugin-test-vst3", "-p", "ruviform-plugin-test-clap"]);
  const vst3Module = copyNamed(fixturePath(fixtureMessages, revision, "vst3"), resolve(out, "selected"));
  const clapModule = copyNamed(fixturePath(fixtureMessages, revision, "clap"), resolve(out, "selected"));

  // Cargo refuses `--features` for a dependency package selected outside the
  // workspace. Select the existing test-only workspace member whose dependency
  // edges enable the adapters' `host` feature; feature unification then makes
  // the pinned upstream artifact-runner bins eligible in this locked build.
  const runnerMessages = build([
    "-p", "synvelis-plugin-test-l1-runner",
    "-p", "ruviform-plugin-vst3",
    "-p", "ruviform-plugin-clap",
  ]);
  const vst3Runner = copyNamed(executable(runnerMessages, "ruviform-plugin-vst3-artifact-runner", revision), resolve(out, "runners"));
  const clapRunner = copyNamed(executable(runnerMessages, "ruviform-plugin-clap-artifact-runner", revision), resolve(out, "runners"));

  // A second independent CLAP build with intentionally different compile
  // options. The ordinary bytes were staged first because the cdylib file
  // name is fixed by the ABI and cargo may replace the same output path.
  const duplicateStdout = run([
    "rustc", "--locked", "--message-format=json-render-diagnostics",
    "-p", "ruviform-plugin-test-clap", "--lib", "--",
    "-C", "debuginfo=1", "-C", "strip=none",
  ], process.env, true);
  const duplicateMessages = parseMessages(duplicateStdout).filter((m) => m.reason === "compiler-artifact");
  const duplicateBuilt = fixturePath(duplicateMessages, revision, "clap");
  const clapDuplicate = copyNamed(duplicateBuilt, resolve(out, "duplicate"));
  if (sha256(clapDuplicate) === sha256(clapModule)) {
    throw new Error("independent duplicate CLAP build produced the same digest");
  }

  const env = { ...process.env };
  const entries = {
    SV1047_RF_VST3_MODULE: vst3Module,
    SV1047_RF_VST3_MODULE_SHA256: sha256(vst3Module),
    SV1047_RF_VST3_RUNNER: vst3Runner,
    SV1047_RF_VST3_RUNNER_SHA256: sha256(vst3Runner),
    SV1047_RF_CLAP_MODULE: clapModule,
    SV1047_RF_CLAP_MODULE_SHA256: sha256(clapModule),
    SV1047_RF_CLAP_RUNNER: clapRunner,
    SV1047_RF_CLAP_RUNNER_SHA256: sha256(clapRunner),
    SV1047_RF_CLAP_DUPLICATE_MODULE: clapDuplicate,
    SV1047_RF_CLAP_DUPLICATE_MODULE_SHA256: sha256(clapDuplicate),
  };
  Object.assign(env, entries);
  const controlledPassed = runCounted([
    "test", "--locked", "-p", "synvelis-app", "--lib", "controlled_real_abi", "--",
    "--ignored", "--test-threads=1", "--nocapture",
  ], env, 4, "controlled_real_abi");
  const productionPassed = runCounted([
    "test", "--locked", "-p", "synvelis-app", "--test", "plugin_catalog",
    "controlled_real_abi_production", "--", "--ignored", "--test-threads=1", "--nocapture",
  ], env, 4, "controlled_real_abi_production");

  const receipt = {
    lane: "real-abi",
    ruviform_revision: revision,
    platform: process.platform,
    test_filter: "controlled_real_abi",
    production_test_filter: "controlled_real_abi_production",
    test_counts: {
      controlled_real_abi: { expected: 4, passed: controlledPassed },
      controlled_real_abi_production: { expected: 4, passed: productionPassed },
      total: { expected: 8, passed: controlledPassed + productionPassed },
    },
    receipts: Object.fromEntries(Object.entries(entries).map(([key, value]) => [key, {
      value,
      sha256: key.endsWith("_SHA256") ? value : undefined,
    }])),
  };
  writeFileSync(resolve(evidence, "plugin-catalog-real-abi.json"), JSON.stringify(receipt, null, 2) + "\n");
}

main();
