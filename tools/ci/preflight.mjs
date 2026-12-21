import { spawnSync } from "node:child_process";
import { lstatSync, readFileSync, realpathSync } from "node:fs";
import { isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { resolvePrScope } from "./pr-scope.mjs";
import { runPrVerification } from "./verify-pr-fast.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
const decoder = new TextDecoder("utf-8", { fatal: true });
const validSha = value => /^[0-9a-f]{40}$/u.test(value);
const validPath = value => value.length <= 4096 && !/[\x00-\x1f\x7f\\]/u.test(value) &&
  value.split("/").every(part => part.length && part !== "." && part !== "..");
const rustCandidate = path => /^crates\/[A-Za-z0-9_.-]+\/.+\.rs$/u.test(path) &&
  !/(?:^|\/)(?:\.cargo|\.github|ci|tools|build\.rs|fixtures?|goldens?)(?:\/|$)/u.test(path);

function command(bin, args, { optional = false } = {}) {
  const out = spawnSync(bin, args, { cwd: root, maxBuffer: 16 * 1024 * 1024, timeout: 30000,
    stdio: ["ignore", "pipe", optional ? "ignore" : "inherit"] });
  if (out.status === 0) return decoder.decode(out.stdout);
  if (optional) return null;
  if (out.error) throw out.error;
  throw new Error(bin + " " + args[0] + " failed: " + (out.signal ?? out.status));
}
function nullPaths(text) {
  if (!text) return [];
  if (!text.endsWith("\0")) throw new Error("incomplete Git path list");
  const paths = text.slice(0, -1).split("\0");
  if (!paths.every(validPath) || paths.length > 2000) throw new Error("unsupported Git path list");
  return paths;
}

const ordinaryMode = new Set(["000000", "100644", "100755"]);

function rawChanges(text) {
  if (!text) return [];
  if (!text.endsWith("\0")) throw new Error("incomplete raw Git diff");
  const pairs = text.slice(0, -1).split("\0");
  if (pairs.length % 2 !== 0 || pairs.length > 4000) throw new Error("invalid raw Git diff");
  const changes = [];
  const seen = new Set();
  for (let i = 0; i < pairs.length; i += 2) {
    const m = /^:([0-7]{6}) ([0-7]{6}) [0-9a-f]+ [0-9a-f]+ ([ADMT])$/u.exec(pairs[i]);
    const path = pairs[i + 1];
    if (!m || !validPath(path) || seen.has(path)) throw new Error("unsupported Git mode, status or path");
    seen.add(path);
    changes.push({ path, deleted: m[3] === "D", ordinary: ordinaryMode.has(m[1]) && ordinaryMode.has(m[2]) });
  }
  return changes;
}

function worktreeKind(path) {
  const file = join(root, path);
  try {
    const stat = lstatSync(file);
    return stat.isFile() && realpathSync(file) === resolve(realpathSync(root), path) ? "file" : "other";
  } catch (error) {
    if (error.code === "ENOENT") return "missing";
    throw error;
  }
}

function blockedPaths(paths, reason) {
  return { mode: "full", paths: [...new Set(paths)].sort(), blocked: true, reason };
}

export function readPreflightChanges({ exec = command, inspect = worktreeKind } = {}) {
  const changes = (...args) => rawChanges(exec("git", ["diff", "--raw", "-z", "--no-renames", "--no-ext-diff", ...args, "--"]));
  let added;
  try {
    // Cargo tests the worktree. Refuse staged paths whose bytes differ from it.
    // Ask the filesystem about staged deletions: ignored recreations will not
    // appear in either `git diff` or `git ls-files --others --exclude-standard`.
    const index = changes("--cached", "HEAD");
    const worktree = changes();
    added = nullPaths(exec("git", ["ls-files", "--others", "--exclude-standard", "-z"]));
    const localPaths = new Set([...worktree.map(change => change.path), ...added]);
    const conflicts = index.filter(change => localPaths.has(change.path) ||
      (change.deleted && inspect(change.path) !== "missing")).map(change => change.path);
    if (conflicts.length) return blockedPaths(conflicts, "staged paths differ from the working tree; reconcile them before preflight");
  } catch {
    return { mode: "full", paths: [], blocked: true, reason: "cannot compare staged and working-tree bytes" };
  }
  try {
    const base = exec("git", ["merge-base", "HEAD", "refs/remotes/origin/main"], { optional: true })?.trim();
    if (!validSha(base ?? "")) return { mode: "full", paths: [], reason: "missing origin/main ancestry" };
    const againstBaseIndex = changes("--cached", base);
    // A deletion can already be committed on the branch and hence absent
    // from index-vs-HEAD. Ignored recreated bytes still mask the PR deletion.
    const recreated = againstBaseIndex.filter(change => change.deleted && inspect(change.path) !== "missing")
      .map(change => change.path);
    if (recreated.length) return blockedPaths(recreated,
      "paths removed from the PR index still exist in the working tree; reconcile them before preflight");
    const tracked = [...changes(base), ...againstBaseIndex];
    const paths = [...new Set([...tracked.map(change => change.path), ...added])].sort();
    const adaptive = paths.length > 0 && tracked.every(change => change.ordinary) &&
      paths.every(path => rustCandidate(path) && inspect(path) === "file");
    return { base, paths, mode: adaptive ? "adaptive" : "full",
      reason: "worktree (including staged/untracked source) versus local origin/main merge base" };
  } catch {
    return { mode: "full", paths: [], reason: "incomplete or ambiguous file coverage" };
  }
}

function lineCounts(path, source) {
  const count = { test: 0, body: 0, attributes: 0 };
  if (!source || source.includes("\0") || /(?:^|\/)(?:fixtures?|goldens?)(?:\/|$)/u.test(path) ||
      !path.endsWith(".rs") || source.startsWith("version https://git-lfs.github.com/spec/")) return count;
  let isTest = /(?:^|\/)tests\/|_test\.rs$/u.test(path);
  const lines = source.split(/\r?\n/u);
  if (lines.at(-1) === "") lines.pop();
  for (const line of lines) {
    if (/^\s*#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]/u.test(line)) isTest = true;
    if (/^\s*#\s*\[\s*test\s*\]/u.test(line)) count.attributes++;
    count[isTest ? "test" : "body"]++;
  }
  return count;
}
export function localTestSize(pairs) {
  const deltas = { test: 0, body: 0, attributes: 0 };
  for (const { path, before, after } of pairs) {
    const old = lineCounts(path, before), next = lineCounts(path, after);
    for (const key of Object.keys(deltas)) deltas[key] += next[key] - old[key];
  }
  return { ...deltas, warning: deltas.test > Math.max(400, deltas.body * 1.2) || deltas.attributes > 20 };
}
function checkedWorktreeSource(path) {
  const filename = join(root, path);
  try {
    const st = lstatSync(filename);
    const inside = relative(realpathSync(root), realpathSync(filename));
    if (!st.isFile() || st.size > 262144 || !inside || inside === ".." ||
        inside.startsWith(".." + (process.platform === "win32" ? "\\" : "/")) || isAbsolute(inside)) return null;
    return decoder.decode(readFileSync(filename));
  } catch (err) {
    if (err.code === "ENOENT") return "";
    return null;
  }
}
function advisory({ base, paths }) {
  if (!base) return { status: "NotRun", reason: "No trusted local base diff" };
  const pairs = [];
  for (const path of paths.filter(rustCandidate)) {
    const before = command("git", ["show", base + ":" + path], { optional: true });
    const after = checkedWorktreeSource(path);
    if (after === null || (before && before.length > 262144)) return { status: "NotRun", reason: "source outside preflight bound" };
    pairs.push({ path, before: before ?? "", after });
  }
  return { status: "Completed", ...localTestSize(pairs) };
}

export function preflight({ planOnly = false } = {}) {
  const changes = readPreflightChanges();
  if (changes.blocked) {
    const result = { scope: { mode: "full", reason: changes.reason, packages: [] },
      estimate: { status: "NotRun", reason: changes.reason }, conflicts: changes.paths };
    if (!planOnly) throw new Error(changes.reason + (changes.paths.length ? ": " + changes.paths.join(", ") : ""));
    console.log("Preflight blocked " + JSON.stringify(result));
    return result;
  }
  let metadata;
  if (changes.mode === "adaptive") {
    try { metadata = JSON.parse(command("cargo", ["metadata", "--locked", "--no-deps", "--format-version", "1"])); }
    catch { /* exact full scope below */ }
  }
  const scope = resolvePrScope({ mode: changes.mode, changedFiles: changes.paths, metadata });
  let estimate;
  try { estimate = advisory(changes); } catch { estimate = { status: "NotRun", reason: "local estimate unavailable" }; }
  console.log("Preflight scope " + JSON.stringify({ ...scope, base: changes.base ?? null, testSize: estimate }));
  if (estimate.warning) console.warn("Test size advisory only: if needed, explain the new coverage in your PR.");
  if (!planOnly) {
    if (scope.mode === "full") process.stdout.write(command("mise", ["run", "test-ci-inputs"]));
    runPrVerification({ mode: scope.mode, packages: scope.packages,
      profile: process.env.MISE_ENV === "ci" ? "ci" : undefined });
  }
  return { scope, estimate };
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  if (process.argv[2] === "--plan") preflight({ planOnly: true });
  else if (process.argv.length === 2) preflight();
  else throw new Error("usage: preflight.mjs [--plan]");
}
