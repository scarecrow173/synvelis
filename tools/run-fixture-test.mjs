// Cargo may move test executables away from their dev-dependency cdylibs.
// Build only the two controlled fixtures and pass the actual locked artifacts
// to the existing tests; never infer them from the test executable's directory.
import { readFileSync, statSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build, fixturePath, lockedRevision, run } from "./run-tim04.mjs";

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

export function runFixtureTest(lane, profile, {
  env = process.env,
  readLock = () => readFileSync(resolve(root, "Cargo.lock"), "utf8"),
  buildFixtures = build,
  isFile = (path) => statSync(path).isFile(),
  runTest = run,
  extraArgs = [],
} = {}) {
  if (!Object.hasOwn(lanes, lane)) throw new Error("expected workspace, app or app-gpui");
  if (profile !== undefined && profile !== "ci") throw new Error("expected default or ci profile");
  const profileArgs = profile === "ci" ? ["--profile", "ci"] : [];
  const childEnv = { ...env };
  // Preserve each suite's explicit override, even when it is invalid.
  // A missing alias uses a locked artifact, never another suite's override.
  const missing = fixtures
    .map(([format, variables]) => [format, variables.filter((variable) => !Object.hasOwn(childEnv, variable))])
    .filter(([, variables]) => variables.length > 0);
  if (missing.length > 0) {
    const revision = lockedRevision(readLock());
    const artifactMessages = buildFixtures([
      ...missing.flatMap(([format]) => ["-p", "ruviform-plugin-test-" + format]),
      ...profileArgs,
    ]);
    for (const [format, variables] of missing) {
      const artifact = fixturePath(artifactMessages, revision, format);
      if (!isFile(artifact)) throw new Error("expected locked fixture file: " + artifact);
      for (const variable of variables) childEnv[variable] = artifact;
    }
  }
  return runTest(["test", "--locked", ...lanes[lane], ...profileArgs, ...extraArgs], childEnv);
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
