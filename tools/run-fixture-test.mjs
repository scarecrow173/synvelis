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
  "app-gpui": ["-p", "synvelis-app", "--features", "gpui-test"],
};
const fixtures = [
  ["vst3", "RUVIFORM_PLUGIN_DOCK_TEST_VST3"],
  ["clap", "RUVIFORM_PLUGIN_DOCK_TEST_CLAP"],
];

export function runFixtureTest(lane, profile, {
  env = process.env,
  readLock = () => readFileSync(resolve(root, "Cargo.lock"), "utf8"),
  buildFixtures = build,
  isFile = (path) => statSync(path).isFile(),
  runTest = run,
} = {}) {
  if (!Object.hasOwn(lanes, lane)) throw new Error("expected workspace or app-gpui");
  if (profile !== undefined && profile !== "ci") throw new Error("expected default or ci profile");
  const profileArgs = profile === "ci" ? ["--profile", "ci"] : [];
  const childEnv = { ...env };
  // Respect the existing explicit overrides, including an explicitly bad
  // path which must fail in the test rather than finding another artifact.
  const missing = fixtures.filter(([, variable]) => !Object.hasOwn(childEnv, variable));
  if (missing.length > 0) {
    const revision = lockedRevision(readLock());
    const artifactMessages = buildFixtures([
      ...missing.flatMap(([format]) => ["-p", "ruviform-plugin-test-" + format]),
      ...profileArgs,
    ]);
    for (const [format, variable] of missing) {
      const artifact = fixturePath(artifactMessages, revision, format);
      if (!isFile(artifact)) throw new Error("expected locked fixture file: " + artifact);
      childEnv[variable] = artifact;
    }
  }
  return runTest(["test", "--locked", ...lanes[lane], ...profileArgs], childEnv);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  runFixtureTest(process.argv[2], process.argv[3]);
}
