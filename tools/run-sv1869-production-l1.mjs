// Exact-lock runtime L1 provisioning acceptance (#1869). This is a
// TEST-only builder, never a source of product runner authority.
import { spawnSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build, copyArtifactsPrivate, fixturePath, lockedRevision, run, sha256File } from "./run-tim04.mjs";
import { runnerPath } from "./run-l1-fixture-test.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const nativeDock = process.argv.slice(2).length === 1 && process.argv[2] === "--native-dock";
if (process.argv.length !== 2 && !nativeDock) throw new Error("expected no arguments or --native-dock");
if (nativeDock && process.platform !== "win32") throw new Error("native dock lane requires Windows");
const revision = lockedRevision(readFileSync(resolve(root, "Cargo.lock"), "utf8"));
const messages = build([
  "-p", "synvelis-plugin-test-l1-runner",
  "-p", "ruviform-plugin-vst3",
  "-p", "ruviform-plugin-clap",
  "-p", "ruviform-plugin-test-vst3",
  "-p", "ruviform-plugin-test-clap",
  "--profile", "ci",
]);

function genericRunner(format) {
  const crate = "ruviform-plugin-" + format;
  const name = crate + "-artifact-runner";
  const pinned = messages.filter((msg) => {
    if (!msg.package_id.startsWith("git+https://github.com/scarecrow173/ruviform.git#" + crate + "@")) return false;
    const source = msg.target.src_path.replaceAll("\\", "/");
    const sha = source.match(/\/git\/checkouts\/ruviform-[0-9a-f]+\/([0-9a-f]{7,40})\/crates\//u)?.[1];
    return sha && revision.startsWith(sha) && source.endsWith("/crates/" + crate + "/src/bin/" + name + ".rs");
  });
  return runnerPath(pinned, name);
}

const inputs = new Map();
for (const format of ["vst3", "clap"]) {
  const stem = "SYNVELIS_L1_PROVISION_" + format.toUpperCase();
  inputs.set(stem + "_ARTIFACT", fixturePath(messages, revision, format));
  inputs.set(stem + "_RUNNER", genericRunner(format));
}
const staged = copyArtifactsPrivate([...inputs.values()]);
try {
  const env = { ...process.env };
  console.error("[sv1869] locked Ruviform " + revision);
  for (const [name, original] of inputs) {
    const path = staged.copies.get(original);
    const digest = sha256File(path);
    env[name] = path;
    env[name + "_SHA256"] = digest;
    console.error("[sv1869] " + name + "=" + path + " sha256=" + digest);
  }
  const prefix = [
    "test", "--locked", "--profile", "ci", "-p", "synvelis-app", "--lib",
  ];
  if (nativeDock) {
    // One actual GPUI app loop per process/format. Do not share a
    // process-global GPUI/Win32 fixture between the two native cases.
    const failed = [];
    for (const format of ["vst3", "clap"]) {
      const result = spawnSync("cargo", [
        ...prefix, "--features", "real-os-scenario",
        "plugin_registry::l1_routes::tests::actual::native_dock::real_" + format + "_selected_docked_editor",
        "--", "--ignored", "--test-threads=1", "--nocapture",
      ], { cwd: root, env, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"], maxBuffer: 32 * 1024 * 1024 });
      if (result.stdout) process.stdout.write(result.stdout);
      if (result.error) throw result.error;
      if (result.status !== 0 || !/test result: ok\. 1 passed;/u.test(result.stdout) ||
          !result.stdout.includes("SV1877_NATIVE_DOCK: PASS " + format)) {
        failed.push(format);
      }
    }
    if (failed.length > 0) throw new Error("actual Native Dock not accepted: " + failed.join(", ") + " (see PASS/NOT_RUN evidence)");
  } else {
    const output = run([
      ...prefix, "plugin_registry::l1_routes::tests::actual::real_",
      "--", "--ignored", "--test-threads=1", "--nocapture",
    ], env, true);
    process.stdout.write(output);
    const summaries = [...output.matchAll(/test result: ok\. (\d+) passed;/gu)];
    if (summaries.length !== 1 || Number(summaries[0][1]) !== 2) {
      throw new Error("expected exactly two actual product L1 fixture cases");
    }
  }
} finally {
  rmSync(staged.dir, { recursive: true, force: true });
}
