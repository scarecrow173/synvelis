// Cargo may move test executables away from their dev-dependency cdylibs.
// Build only the two controlled fixtures and pass the actual locked artifacts
// to the existing tests; never infer them from the test executable's directory.
import { readFileSync, rmSync, statSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build, copyArtifactsPrivate, fixturePath, lockedRevision, run, sha256File } from "./run-tim04.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const lanes = {
  workspace: ["--workspace"],
  app: ["-p", "synvelis-app"],
  "app-gpui": ["-p", "synvelis-app", "--features", "gpui-test"],
};
const fixtures = [
  ["vst3", ["RUVIFORM_PLUGIN_DOCK_TEST_VST3", "SYNVELIS_TIM03_REAL_ABI_VST3", "SYNVELIS_PLUGIN_REGISTRY_VST3"]],
  ["clap", ["RUVIFORM_PLUGIN_DOCK_TEST_CLAP", "SYNVELIS_TIM03_REAL_ABI_CLAP", "SYNVELIS_PLUGIN_REGISTRY_CLAP"]],
];
// Non-ignored production-registry L1 cases in plugin_dock_probe run in
// the generic lane, so the lane must supply the same locked-build runner
// executables the dedicated L1 lanes pass — never leave them to a
// profile-root fallback or an implicit NotRun. Building this one package
// produces both runner binaries and both fixture cdylibs in a single
// locked invocation because the runner package declares the fixture
// crates as artifact-producing dependency edges.
const runnerPackage = "synvelis-plugin-test-l1-runner";
const runners = [
  ["synvelis-plugin-test-vst3-l1-runner", "SYNVELIS_TIM03_L1_VST3_RUNNER"],
  ["synvelis-plugin-test-clap-l1-runner", "SYNVELIS_TIM03_L1_CLAP_RUNNER"],
];

export function withLockedFixtureEnvironment(profile, execute, {
  env = process.env,
  readLock = () => readFileSync(resolve(root, "Cargo.lock"), "utf8"),
  buildFixtures = build,
  isFile = (path) => statSync(path).isFile(),
  copyArtifacts = copyArtifactsPrivate,
} = {}) {
  if (profile !== undefined && profile !== "ci") throw new Error("expected default or ci profile");
  const profileArgs = profile === "ci" ? ["--profile", "ci"] : [];
  const privateDirs = [];
  const childEnv = { ...env };
  // Preserve each suite's explicit override, even when it is invalid.
  // A missing alias uses a locked artifact, never another suite's override.
  const missing = fixtures
    .map(([format, variables]) => [format, variables.filter((variable) => !Object.hasOwn(childEnv, variable))])
    .filter(([, variables]) => variables.length > 0);
  const missingRunners = runners.filter(([, variable]) => !Object.hasOwn(childEnv, variable));
  if (missing.length > 0 || missingRunners.length > 0) {
    const revision = lockedRevision(readLock());
    const artifactMessages = buildFixtures(["-p", runnerPackage, ...profileArgs]);
    for (const [format, variables] of missing) {
      const artifact = fixturePath(artifactMessages, revision, format);
      if (!isFile(artifact)) throw new Error("expected locked fixture file: " + artifact);
      for (const variable of variables) childEnv[variable] = artifact;
    }
    if (missingRunners.length > 0) {
      const resolved = new Map();
      for (const [targetName, variable] of missingRunners) {
        const executables = artifactMessages
          .filter((m) => m.target.name === targetName && m.target.kind.includes("bin") && m.executable)
          .map((m) => m.executable);
        if (executables.length !== 1) {
          throw new Error("expected exactly one locked " + targetName + " artifact; got " + executables.length);
        }
        if (!isFile(executables[0])) throw new Error("expected locked runner file: " + executables[0]);
        resolved.set(variable, executables[0]);
      }
      // The bin executables sit at one conventional profile-root path per
      // target name, which a different-feature build can overwrite while a
      // fresh fingerprint still attributes this invocation to it. Hand the
      // tests byte-verified private copies of the exact executables cargo
      // attributed to this locked build instead.
      const staged = copyArtifacts([...resolved.values()]);
      privateDirs.push(staged.dir);
      for (const [variable, executable] of resolved) childEnv[variable] = staged.copies.get(executable);
    }
    console.error("[fixture-test] locked ruviform revision " + revision);
    for (const variable of Object.keys(childEnv).filter((name) => name.startsWith("RUVIFORM_PLUGIN_DOCK_TEST_") || name.startsWith("SYNVELIS_TIM03_L1_"))) {
      let digest = "unreadable";
      try {
        digest = sha256File(childEnv[variable]);
      } catch { /* evidence degrades; the artifact contract above is unaffected */ }
      console.error("[fixture-test] " + variable + "=" + childEnv[variable] + " sha256=" + digest);
    }
  }
  try {
    return execute(childEnv);
  } finally {
    for (const dir of privateDirs) {
      try {
        rmSync(dir, { recursive: true, force: true });
      } catch { /* a still-running child may lock the copy; the temp OS reaps it */ }
    }
  }
}

export function runFixtureTest(lane, profile, {
  runTest = run, extraArgs = [], ...fixtureDependencies
} = {}) {
  if (!Object.hasOwn(lanes, lane)) throw new Error("expected workspace, app or app-gpui");
  const profileArgs = profile === "ci" ? ["--profile", "ci"] : [];
  return withLockedFixtureEnvironment(profile, (childEnv) =>
    runTest(["test", "--locked", ...lanes[lane], ...profileArgs, ...extraArgs], childEnv), fixtureDependencies);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  // `lane [ci] [extra cargo test args...]` — only the literal `ci` is a
  // profile token; everything else after the lane is passed through to
  // cargo test verbatim (including any `--` harness separator).
  const [, , lane, second, ...rest] = process.argv;
  const profile = second === "ci" ? "ci" : undefined;
  const extraArgs = second === undefined || second === "ci" ? rest : [second, ...rest];
  runFixtureTest(lane, profile, { extraArgs });
}
