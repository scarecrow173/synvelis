import { accessSync, constants } from "node:fs";
import { spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { planScopedNextest, runScopedNextest } from "./scoped-nextest.mjs";

const repoRoot = fileURLToPath(new URL("../../", import.meta.url));
const app = "synvelis-app";
const cargoProfile = profile => profile ? ["--profile", profile] : [];

export function planPrVerification({ mode, packages, profile }) {
  const nextest = planScopedNextest({ mode, packages, profile });
  const scoped = mode === "adaptive";
  const native = !scoped || packages.includes(app);
  const scope = scoped ? packages.flatMap(name => ["-p", name]) : ["--workspace"];
  const profileArgs = cargoProfile(profile);
  return {
    mode, native, nextest,
    format: ["run", "fmt-check"],
    lint: ["clippy", "--locked", ...scope, "--all-targets",
      ...(native ? ["--features", app + "/native"] : []), ...profileArgs, "--", "-D", "warnings"],
    link: native ? ["build", "--locked", "-p", app, "--features", "native", "--bin", "synvelis-native", ...profileArgs] : null,
    nativeProfileDir: profile ?? "debug",
    gpuiList: mode === "mq-full" ? ["test", "--locked", "-p", app, "--features", "gpui-test",
      ...profileArgs, "--test", "scenario_gpui", "--", "--list"] : null,
    gpuiTest: mode === "mq-full" ? ["run", "test-app-gpui"] : null,
  };
}
export function countSelectedScenarioTests(text) {
  return text.split(/\r?\n/u).filter(line => /\S: test$/u.test(line)).length;
}

function invoke(cmd, args, { env, capture = false }) {
  const response = spawnSync(cmd, args, { cwd: repoRoot, env, encoding: "utf8",
    stdio: ["ignore", capture ? "pipe" : "inherit", "inherit"], maxBuffer: 16 * 1024 * 1024 });
  if (response.error) throw response.error;
  if (response.status !== 0) throw new Error(cmd + " " + args.join(" ") + " exited " + (response.signal ?? response.status));
  return response.stdout;
}
function verifyLinked({ profileDir, env, checkLld, command }) {
  const filename = "synvelis-native" + (process.platform === "win32" ? ".exe" : "");
  const path = join(resolve(repoRoot, env.CARGO_TARGET_DIR ?? "target"), profileDir, filename);
  accessSync(path, process.platform === "win32" ? constants.F_OK : constants.X_OK);
  if (checkLld && !/Linker: LLD(?:\s|$)/u.test(command("readelf", ["--string-dump=.comment", path], { env, capture: true }))) {
    throw new Error("linked product ELF does not identify the standard LLD linker");
  }
}

export function runPrVerification(inputs, { env = process.env, command = invoke, nextest = runScopedNextest,
    attestNative = verifyLinked, checkLld = env.GITHUB_ACTIONS === "true" && process.platform === "linux" } = {}) {
  const plan = planPrVerification(inputs);
  command("mise", plan.format, { env });
  command("cargo", plan.lint, { env });
  nextest(inputs, { env });
  if (plan.link) {
    command("cargo", plan.link, { env });
    attestNative({ profileDir: plan.nativeProfileDir, env, checkLld, command });
  }
  if (plan.gpuiList) {
    const list = command("cargo", plan.gpuiList, { env, capture: true });
    const count = countSelectedScenarioTests(list);
    if (count === 0) throw new Error("gpui-test scenario selection is empty");
    console.log("gpui-test scenario tests: " + count);
    command("mise", plan.gpuiTest, { env });
  }
  return plan;
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  const env = process.env;
  const mode = env.VERIFY_MODE ?? "full";
  const packages = JSON.parse(env.PR_PACKAGES ?? "[]");
  const inputs = { mode, packages, profile: env.MISE_ENV === "ci" ? "ci" : undefined };
  if (process.argv[2] === "--plan") console.log(JSON.stringify(planPrVerification(inputs)));
  else if (process.argv.length === 2) runPrVerification(inputs);
  else throw new Error("usage: verify-pr-fast.mjs [--plan]");
}
