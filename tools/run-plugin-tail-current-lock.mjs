// Linux-only test harness for the current-lock real plugin tail contracts.
// Do not discover artifacts by target directory layout or accept a user-selected
// stale binary: receipt inputs come from these exact locked Cargo invocations.
import { execFileSync } from "node:child_process";
import { readFileSync, realpathSync, rmSync, statSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { lockedRevision, sha256File } from "./run-tim04.mjs";
import { mkdtempTestTmp } from "./test-tmp.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const formats = ["vst3", "clap"];
const testCases = Object.freeze({
  plugin_tail_l1: [
    "stateful_vst3_revalidates_zero_only_for_the_same_live_unchanged_binding",
    "equal_numeric_bindings_in_different_hosts_do_not_share_evidence",
    "reused_slot_after_vst3_reconnect_rejects_the_retired_tail_proof",
  ],
  tim04_offline_export_l1: [
    "tail_gate::live_tail_gate_publishes_same_state_and_bit_exact_pcm",
    "tail_gate::live_tail_gate_keeps_last_good_on_real_state_mutation",
    "tail_gate::live_tail_gate_refuses_another_connection_generation_before_staging",
    "tail_gate::live_tail_gate_does_not_publish_without_independent_offline_attestation",
    "tail_gate::live_tail_gate_refuses_real_clap_state_without_a_tail_extension",
    "tail_gate::live_tail_gate_publishes_stateful_clap_zero_tail_and_bit_exact_pcm",
    "tail_gate::live_tail_gate_keeps_last_good_when_stateful_clap_gain_changes",
    "tail_gate::live_tail_gate_explicit_cap_keeps_missing_extension_estimated_and_rejects_state_drift",
  ],
});

function output(executable, args, cwd, env = process.env) {
  return execFileSync(executable, args, {
    cwd, env, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"],
    maxBuffer: 32 * 1024 * 1024,
  });
}

export function assertFixtureCheckout(revision, actual, status) {
  if (!/^[0-9a-f]{40}$/u.test(revision) || revision !== actual.trim()) {
    throw new Error("Ruviform fixture checkout must exactly match the single Synvelis Cargo.lock revision");
  }
  if (status.trim()) throw new Error("Ruviform fixture checkout must be clean");
}

export function resolveArtifact(messages, manifest, format, kind) {
  if (!formats.includes(format) || !["runner", "fixture"].includes(kind)) {
    throw new Error("unsupported artifact selection");
  }
  const name = kind === "runner" ? `ruviform-plugin-${format}-artifact-runner` : `ruviform_plugin_test_${format}`;
  const filename = kind === "runner" ? name : `lib${name}.so`;
  const paths = messages.filter((entry) => entry.reason === "compiler-artifact" &&
    entry.manifest_path === manifest && entry.target?.name === name &&
    (kind === "runner" ? entry.target.kind?.includes("bin") : entry.target.crate_types?.includes("cdylib")))
    .flatMap((entry) => (kind === "runner" ? [entry.executable] : entry.filenames ?? [])
      .filter((path) => typeof path === "string" && basename(path) === filename));
  if (paths.length !== 1) throw new Error(`expected one ${format} ${kind}; got ${paths.length}`);
  return paths[0];
}

export function cargoArtifacts(checkout, target, args) {
  return output("cargo", ["build", "--locked", "--profile", "ci", "--target-dir", target,
    "--message-format=json-render-diagnostics", ...args], checkout)
    .split(/\r?\n/u).filter(Boolean).map((line) => JSON.parse(line));
}

function receipt(env, key, path) {
  if (!statSync(path).isFile()) throw new Error("expected artifact file: " + path);
  env[key] = path;
  env[key + "_SHA256"] = sha256File(path);
  console.error(`[current-lock-tail] ${key}=${path} sha256=${env[key + "_SHA256"]}`);
}

export function assertNonEmptyCases(list, target) {
  const expected = testCases[target];
  if (!expected) throw new Error("unknown tail test target " + target);
  const actual = list.split(/\r?\n/u).filter((line) => line.endsWith(": test"));
  for (const name of expected) {
    if (actual.filter((line) => line === name + ": test").length !== 1) {
      throw new Error(`expected exactly one ignored ${target}/${name}`);
    }
  }
}

function testTarget(target, env) {
  const args = ["test", "--locked", "--profile", "ci", "-p", "synvelis-render", "--test", target];
  const selection = target === "tim04_offline_export_l1" ? "tail_gate::" : "";
  const exact = selection ? [selection] : [];
  assertNonEmptyCases(output("cargo", [...args, "--", "--ignored", "--list", ...exact], root, env), target);
  execFileSync("cargo", [...args, "--", "--ignored", "--test-threads=1", "--nocapture", ...exact],
    { cwd: root, env, stdio: "inherit" });
}

export function execute(cwd) {
  if (process.platform !== "linux") throw new Error("Linux first-party .so fixture lane only");
  const checkout = realpathSync(resolve(cwd));
  const revision = lockedRevision(readFileSync(join(root, "Cargo.lock"), "utf8"));
  assertFixtureCheckout(revision, output("git", ["rev-parse", "HEAD"], checkout),
    output("git", ["status", "--porcelain"], checkout));
  console.error("[current-lock-tail] Ruviform source revision=" + revision);
  const scratch = mkdtempTestTmp("synvelis-current-lock-tail-");
  const defaultTarget = join(scratch, "default");
  const optInTarget = join(scratch, "stateful-tail");
  const env = {
    ...process.env, SV1048_RF_RUNNER_REVISION: revision, SV1048_CLAP_TAIL_FIXTURE_REVISION: revision,
  };
  try {
    const runners = cargoArtifacts(checkout, defaultTarget, formats.flatMap((format) =>
      ["-p", `ruviform-plugin-${format}`, "--bin", `ruviform-plugin-${format}-artifact-runner`])
      .concat(["--features", "ruviform-plugin-vst3/host,ruviform-plugin-clap/host"]));
    const fixtures = cargoArtifacts(checkout, defaultTarget, [
      "-p", "ruviform-plugin-test-vst3", "-p", "ruviform-plugin-test-clap", "--no-default-features", "--lib",
    ]);
    for (const format of formats) {
      const label = format.toUpperCase();
      receipt(env, `SV1048_${label}_RUNNER`, resolveArtifact(runners,
        join(checkout, "crates", `ruviform-plugin-${format}`, "Cargo.toml"), format, "runner"));
      receipt(env, `SV1048_${label}_ARTIFACT`, resolveArtifact(fixtures,
        join(checkout, "crates", `ruviform-plugin-test-${format}`, "Cargo.toml"), format, "fixture"));
    }
    const optInFixtures = cargoArtifacts(checkout, optInTarget, [
      "-p", "ruviform-plugin-test-clap", "--no-default-features", "--features", "stateful-tail-fixture", "--lib",
    ]);
    receipt(env, "SV1048_CLAP_TAIL_ARTIFACT", resolveArtifact(optInFixtures,
      join(checkout, "crates", "ruviform-plugin-test-clap", "Cargo.toml"), "clap", "fixture"));
    if (env.SV1048_CLAP_TAIL_ARTIFACT_SHA256 === env.SV1048_CLAP_ARTIFACT_SHA256) {
      throw new Error("legacy and opt-in CLAP fixture digests overlap");
    }
    for (const target of Object.keys(testCases)) testTarget(target, env);
  } finally {
    try { rmSync(scratch, { recursive: true, force: true }); }
    catch { /* The fixture-root janitor can reap transient native outputs. */ }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.length !== 3) throw new Error("usage: node tools/run-plugin-tail-current-lock.mjs <clean locked Ruviform checkout>");
  execute(process.argv[2]);
}
