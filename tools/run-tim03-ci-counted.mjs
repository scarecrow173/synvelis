// Execute existing, unfiltered TIM-03 acceptance lanes. Shape probes remain
// diagnostic and do not contribute to the Full CI proof.
import { spawnSync } from "node:child_process";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
export const expected = Object.freeze({
  "automation-frame-matrix": Object.freeze([2]),
  "capability-matrix": Object.freeze([2]),
  "fault-isolation": Object.freeze([18]),
  "frame-boundary-matrix": Object.freeze([7,8,10,21,2]),
  "instrument-transport": Object.freeze([2]),
  "l1": Object.freeze([2]),
  "loop-automation-coexistence": Object.freeze([2]),
  "s1-clap": Object.freeze([1]),
  "s1-vst3": Object.freeze([1]),
  "stateful-boundary": Object.freeze([2]),
  "transport": Object.freeze([4]),
  "dynamic-musical-transport": Object.freeze([4]),
  "scheduled-negative": Object.freeze([2]),
  "scheduled-plan-install": Object.freeze([2]),
});

export function assertEvidence(task, stdout) {
  const required = expected[task];
  if (!Object.hasOwn(expected, task)) throw new Error("unknown TIM-03 lane: " + task);
  const totals = [...stdout.matchAll(/^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;/gmu)];
  const counts = totals.map((row) => row[1] === "ok" && row[3] === "0" && row[4] === "0" ? Number(row[2]) : -1);
  const sorted = values => [...values].sort((a, b) => a - b).join(",");
  if (sorted(counts) !== sorted(required)) {
    throw new Error(task + " expected nonempty exact passing suite counts " + required + ", got " + counts);
  }
}

export function lockedEnv(env) {
  return Object.fromEntries(Object.entries(env).filter(([key]) =>
    !/^(?:RUVIFORM_PLUGIN_DOCK_TEST_(?:CLAP|VST3)|SYNVELIS_(?:TIM03_L1_(?:CLAP_RUNNER|VST3_RUNNER|PLUGIN_DIR)|(?:TIM03_REAL_ABI_|PLUGIN_REGISTRY_)(?:CLAP|VST3)))$/u.test(key.toUpperCase())));
}

function execute() {
  for (const task of Object.keys(expected)) {
    const result = spawnSync("mise", ["run", "test-tim03-" + task], {
      cwd: root, env: lockedEnv(process.env), encoding: "utf8", stdio: ["ignore", "pipe", "inherit"],
      maxBuffer: 32 * 1024 * 1024,
    });
    if (result.stdout) process.stdout.write(result.stdout);
    if (result.error) throw result.error;
    if (result.status !== 0) throw new Error(task + " failed: " + (result.signal ?? result.status));
    assertEvidence(task, result.stdout);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.length !== 2) throw new Error("the counted TIM-03 lane does not accept test filters");
  execute();
}
