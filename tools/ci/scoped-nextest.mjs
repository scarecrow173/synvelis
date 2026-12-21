// Use the same locked plugin fixtures/runner executables as the Cargo test lanes.
// Package inputs stay argument vectors, never strings evaluated by the shell.
import { run } from "../run-tim04.mjs";
import { withLockedFixtureEnvironment } from "../run-fixture-test.mjs";

export const FIXTURE_PACKAGES = Object.freeze([
  "synvelis-app", "synvelis-player", "synvelis-plugin-test-l1-runner",
]);
const packageName = /^[a-zA-Z0-9_-]+$/;

export function planScopedNextest({ mode, packages, profile }) {
  if (!["adaptive", "full", "mq-full"].includes(mode)) throw new Error("unknown verification mode");
  if (profile !== undefined && profile !== "ci") throw new Error("unknown Cargo profile");
  const adaptive = mode === "adaptive";
  if (adaptive && (!Array.isArray(packages) || packages.length === 0 ||
      packages.some((name) => typeof name !== "string" || !packageName.test(name) || name.startsWith("-")) ||
      new Set(packages).size !== packages.length)) {
    throw new Error("adaptive nextest requires distinct workspace package names");
  }
  return {
    args: ["nextest", "run", "--locked", "--no-tests=fail",
      ...(profile === "ci" ? ["--cargo-profile", "ci"] : []),
      ...(adaptive ? packages.flatMap((name) => ["-p", name]) : ["--workspace"])],
    needsFixtures: !adaptive || packages.some((name) => FIXTURE_PACKAGES.includes(name)),
  };
}

export function runScopedNextest(inputs, {
  env = process.env,
  runTest = run,
  provision = withLockedFixtureEnvironment,
} = {}) {
  const { args, needsFixtures } = planScopedNextest(inputs);
  const execute = (preparedEnv) => runTest(args, preparedEnv);
  return needsFixtures ? provision(inputs.profile, execute, { env }) : execute(env);
}
