// L1 artifact lanes must use the runner executables and fixture cdylibs
// produced by one exact locked build. Cargo's target-directory layout is
// not an API, mtime is not a correctness signal, and a profile-root copy
// staged by a previous run must never become its own evidence: resolve
// everything from the compiler-artifact messages of a single
// `cargo build -p synvelis-plugin-test-l1-runner` invocation and pass the
// paths to the tests through the explicit environment contract.
import { createHash } from "node:crypto";
import { readFileSync, rmSync, statSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build, copyArtifactsPrivate, fixturePath, lockedRevision, run, sha256File } from "./run-tim04.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const runnerPackage = "synvelis-plugin-test-l1-runner";
const runners = [
  ["synvelis-plugin-test-vst3-l1-runner", "SYNVELIS_TIM03_L1_VST3_RUNNER"],
  ["synvelis-plugin-test-clap-l1-runner", "SYNVELIS_TIM03_L1_CLAP_RUNNER"],
];
const fixtures = [
  ["vst3", ["RUVIFORM_PLUGIN_DOCK_TEST_VST3", "SYNVELIS_TIM03_REAL_ABI_VST3", "SYNVELIS_PLUGIN_REGISTRY_VST3"]],
  ["clap", ["RUVIFORM_PLUGIN_DOCK_TEST_CLAP", "SYNVELIS_TIM03_REAL_ABI_CLAP", "SYNVELIS_PLUGIN_REGISTRY_CLAP"]],
];

function one(paths, name) {
  if (paths.length !== 1) throw new Error("expected exactly one locked " + name + " artifact; got " + paths.length);
  return paths[0];
}

export function runnerPath(messages, targetName) {
  return one(messages.filter((m) => m.target.name === targetName && m.target.kind.includes("bin") && m.executable)
    .map((m) => m.executable), targetName);
}

export function runL1Test(testArgs, {
  env = process.env,
  readLock = () => readFileSync(resolve(root, "Cargo.lock"), "utf8"),
  buildRunner = build,
  isFile = (path) => statSync(path).isFile(),
  copyArtifacts = copyArtifactsPrivate,
  runTest = run,
} = {}) {
  if (!Array.isArray(testArgs) || testArgs.length === 0) throw new Error("expected cargo test arguments");
  const privateDirs = [];
  const childEnv = { ...env };
  // Preserve every explicit override verbatim. Only missing variables are
  // filled, and only from the one locked build below — never from another
  // suite's override, a staged copy, or a directory scan.
  const missingFixtures = fixtures
    .map(([format, variables]) => [format, variables.filter((variable) => !Object.hasOwn(childEnv, variable))])
    .filter(([, variables]) => variables.length > 0);
  const missingRunners = runners.filter(([, variable]) => !Object.hasOwn(childEnv, variable));
  if (missingFixtures.length > 0 || missingRunners.length > 0) {
    const revision = lockedRevision(readLock());
    const messages = buildRunner(["-p", runnerPackage]);
    for (const [format, variables] of missingFixtures) {
      const artifact = fixturePath(messages, revision, format);
      if (!isFile(artifact)) throw new Error("expected locked fixture file: " + artifact);
      for (const variable of variables) childEnv[variable] = artifact;
    }
    if (missingRunners.length > 0) {
      const resolved = new Map();
      for (const [targetName, variable] of missingRunners) {
        const executable = runnerPath(messages, targetName);
        if (!isFile(executable)) throw new Error("expected locked runner file: " + executable);
        resolved.set(variable, executable);
      }
      // Bin executables live at one conventional profile-root path per
      // target name, which a different-feature build can overwrite while
      // this build's fresh fingerprint still points at it. Hand the tests
      // byte-verified private copies of the exact executables cargo
      // attributed to this invocation instead.
      const staged = copyArtifacts([...resolved.values()]);
      privateDirs.push(staged.dir);
      for (const [variable, executable] of resolved) childEnv[variable] = staged.copies.get(executable);
    }
    // Self-evidencing lane output: every resolved artifact is attributed
    // to the locked ruviform revision and its exact bytes. Hash failures
    // degrade to the path only; resolution above already failed closed.
    console.error("[l1-fixture-test] locked ruviform revision " + revision);
    for (const [format, variables] of fixtures) {
      for (const variable of variables.concat(format === "vst3" ? [runners[0][1]] : [runners[1][1]])) {
        const path = childEnv[variable];
        if (!path) continue;
        let digest = "unreadable";
        try {
          digest = createHash("sha256").update(readFileSync(path)).digest("hex");
        } catch { /* evidence degrades; the artifact contract above is unaffected */ }
        console.error("[l1-fixture-test] " + variable + "=" + path + " sha256=" + digest);
      }
    }
  }
  try {
    return runTest(["test", "--locked", ...testArgs], childEnv);
  } finally {
    for (const dir of privateDirs) {
      try {
        rmSync(dir, { recursive: true, force: true });
      } catch { /* a still-running child may lock the copy; the temp OS reaps it */ }
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  runL1Test(process.argv.slice(2));
}
