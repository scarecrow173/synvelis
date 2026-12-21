// Linux VST3 preset-file interchange through the real current-lock fixture.
import { execFileSync } from "node:child_process";
import { readFileSync, realpathSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { assertFixtureCheckout, cargoArtifacts, resolveArtifact } from "./run-plugin-tail-current-lock.mjs";
import { lockedRevision, sha256File } from "./run-tim04.mjs";
import { mkdtempTestTmp } from "./test-tmp.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const names = [
  "real_single_component_preset_restores_live_state_and_pcm",
  "real_distributed_preset_restores_live_state_and_pcm",
];

function execute(path) {
  if (process.platform !== "linux") throw new Error("Linux first-party .so fixture lane only");
  const checkout = realpathSync(resolve(path));
  const revision = lockedRevision(readFileSync(join(root, "Cargo.lock"), "utf8"));
  const git = (args) => execFileSync("git", args, { cwd: checkout, encoding: "utf8" });
  assertFixtureCheckout(revision, git(["rev-parse", "HEAD"]), git(["status", "--porcelain"]));
  const scratch = mkdtempTestTmp("synvelis-current-lock-vstpreset-");
  try {
    const artifact = resolveArtifact(cargoArtifacts(checkout, scratch, [
      "-p", "ruviform-plugin-test-vst3", "--no-default-features", "--lib",
    ]), join(checkout, "crates", "ruviform-plugin-test-vst3", "Cargo.toml"), "vst3", "fixture");
    const digest = sha256File(artifact);
    console.error(`[current-lock-vstpreset] revision=${revision} fixture=${artifact} sha256=${digest}`);
    const args = ["test", "--locked", "--profile", "ci", "-p", "synvelis-player", "--test", "vstpreset_io", "--", "--ignored"];
    const env = { ...process.env, SV1065_RF_FIXTURE_REVISION: revision, SV1065_VST3_MODULE: artifact, SV1065_VST3_MODULE_SHA256: digest };
    const available = execFileSync("cargo", [...args, "--list"], { cwd: root, env, encoding: "utf8" }).split(/\r?\n/u);
    if (available.filter((line) => line.endsWith(": test")).length !== names.length ||
        names.some((name) => available.filter((line) => line === `${name}: test`).length !== 1)) {
      throw new Error("expected both unique current-lock VST3 preset component arrangements");
    }
    execFileSync("cargo", [...args, "--test-threads=1", "--nocapture"], { cwd: root, env, stdio: "inherit" });
  } finally {
    try { rmSync(scratch, { recursive: true, force: true }); }
    catch { /* Fixture-root janitor can reap transient native outputs. */ }
  }
}

if (process.argv.length !== 3) throw new Error("usage: node tools/run-vstpreset-current-lock.mjs <clean locked Ruviform checkout>");
execute(process.argv[2]);
