// Opt-in real ABI tests must use artifacts produced by the exact locked
// build. Cargo's layout is not an API: use compiler-artifact messages.
import { spawnSync } from "node:child_process";
import { readFileSync, statSync } from "node:fs";
import { basename, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const lanes = {
  real: ["synvelis-player", "tim04_real_abi_state"],
  l1: ["synvelis-player", "tim04_l1_abi_state"],
  offline: ["synvelis-render", "tim04_offline_export_l1"],
};
const runner = "tim04-l1-plugin-runner";

export function run(args, env, capture = false) {
  const result = spawnSync("cargo", args, {
    cwd: root, env, encoding: "utf8", stdio: ["ignore", capture ? "pipe" : "inherit", "inherit"],
    maxBuffer: 32 * 1024 * 1024,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error("cargo " + args.join(" ") + " failed: " + (result.signal ?? result.status));
  return result.stdout;
}

export function build(args) {
  return run(["build", "--locked", "--message-format=json-render-diagnostics", ...args], process.env, true)
    .split(/\r?\n/u).filter(Boolean).map((s) => JSON.parse(s))
    .filter((m) => m.reason === "compiler-artifact");
}

function one(paths, name) {
  if (paths.length !== 1) throw new Error("expected exactly one locked " + name + " artifact; got " + paths.length);
  return paths[0];
}

export function lockedRevision(lock) {
  const revisions = [...lock.matchAll(/^source = "git\+https:\/\/github\.com\/scarecrow173\/ruviform\.git#([0-9a-f]{40})"\r?$/gmu)];
  return one([...new Set(revisions.map((match) => match[1]))], "Ruviform revision");
}

export function fixturePath(messages, revision, format, platform = process.platform) {
  if (!["clap", "vst3"].includes(format)) throw new Error("unknown fixture");
  const name = "ruviform_plugin_test_" + format;
  const crate = name.replaceAll("_", "-");
  const filename = platform === "win32" ? name + ".dll" : "lib" + name + (platform === "darwin" ? ".dylib" : ".so");
  const paths = [];
  for (const msg of messages) {
    if (msg.target.name !== name || !msg.target.crate_types.includes("cdylib")) continue;
    if (!msg.package_id.startsWith("git+https://github.com/scarecrow173/ruviform.git#" + crate + "@")) continue;
    const src = msg.target.src_path.replaceAll("\\", "/");
    const sha = src.match(/\/git\/checkouts\/ruviform-[0-9a-f]+\/([0-9a-f]{7,40})\/crates\//u)?.[1];
    if (!sha || !revision.startsWith(sha) || !src.endsWith("/crates/" + crate + "/src/lib.rs")) continue;
    paths.push(...msg.filenames.filter((path) => basename(path.replaceAll("\\", "/")) === filename));
  }
  return one(paths, crate);
}

export function tim04TestArgs(lane) {
  if (!Object.hasOwn(lanes, lane)) throw new Error("use real, l1 or offline");
  const [pkg, test] = lanes[lane];
  // The legacy offline lane has no separate generic-runner or cross-source
  // module receipts; it must not select the explicitly staged tail tests.
  const scope = lane === "offline" ? ["--skip", "tail_gate::"] : [];
  return ["test", "--locked", "-p", pkg, "--test", test, "--", "--ignored", "--test-threads=1", "--nocapture", ...scope];
}

function execute(lane) {
  const testArgs = tim04TestArgs(lane);
  const env = { ...process.env };
  const revision = lockedRevision(readFileSync(resolve(root, "Cargo.lock"), "utf8"));
  const built = build(["-p", "ruviform-plugin-test-vst3", "-p", "ruviform-plugin-test-clap"]);
  for (const fmt of ["vst3", "clap"]) {
    const variable = "SYNVELIS_TIM04_TEST_" + fmt.toUpperCase() + "_PATH";
    const path = fixturePath(built, revision, fmt);
    if (!statSync(path).isFile()) throw new Error("missing " + path);
    // Keep intentional test overrides observable; never replace a missing
    // explicit artifact with a different one behind the caller's back.
    if (!env[variable]) env[variable] = env["RUVIFORM_PLUGIN_DOCK_TEST_" + fmt.toUpperCase()] && lane === "real"
      ? env["RUVIFORM_PLUGIN_DOCK_TEST_" + fmt.toUpperCase()] : path;
  }
  if (lane !== "real") {
    const binaries = build(["-p", "synvelis-player", "--bin", runner]);
    const executable = one(binaries.filter((m) => m.target.name === runner && m.target.kind.includes("bin") && m.executable)
      .map((m) => m.executable), runner);
    if (!statSync(executable).isFile()) throw new Error("missing " + executable);
    env.SYNVELIS_TIM04_RUNNER = executable;
  }
  run(testArgs, env);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) execute(process.argv[2]);
