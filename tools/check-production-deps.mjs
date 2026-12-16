// TA-001: inspect resolved production dependencies, not declared features or
// the separate headless-GUI exclusion list. Cargo metadata format 1:
// https://doc.rust-lang.org/cargo/commands/cargo-metadata.html
import { execFileSync } from "node:child_process";
import { readFileSync, realpathSync } from "node:fs";
import { join, resolve } from "node:path";

const TARGET = "x86_64-unknown-linux-gnu";
const ROOT = resolve(import.meta.dirname, "..");
const COMMIT = /^[0-9a-f]{40}$/;
const META_ARGS = [
  "metadata", "--locked", "--offline", "--format-version", "1",
  "--filter-platform", TARGET,
];

class InvalidInput extends Error {}

function requireInput(condition, message) {
  if (!condition) throw new InvalidInput(message);
}

function identifier(value) {
  return typeof value === "string" && value.length > 0;
}

// Only classify these first-party origins. A package ID is used as an opaque
// join key; neither a package name nor a dependency's rename proves ownership.
function ownedGitSource(source) {
  if (typeof source !== "string" || !source.startsWith("git+")) return null;
  let url;
  try {
    url = new URL(source.slice(4));
  } catch {
    return null;
  }
  const transport =
    (url.protocol === "https:" && url.username === "") ||
    (url.protocol === "ssh:" && url.username === "git");
  if (!transport || url.hostname !== "github.com" || url.port || url.password) {
    return null;
  }
  const [, repo] = url.pathname.match(/^\/scarecrow173\/(ruviform|synvelis)(?:\.git)?\/?$/i) ?? [];
  if (!repo) return null;
  requireInput(COMMIT.test(url.hash.slice(1)), "unresolved Git source: " + source);
  return { repo: repo.toLowerCase(), sha: url.hash.slice(1) };
}

function ruviformLockSource(lockfile) {
  const sources = new Map();
  for (const [, source] of lockfile.matchAll(/^\s*source\s*=\s*"([^"]+)"\s*$/gm)) {
    const owner = ownedGitSource(source);
    if (owner?.repo === "ruviform") sources.set(source, owner.sha);
  }
  requireInput(sources.size === 1, "expected one canonical Ruviform source in Cargo.lock");
  const [[source, sha]] = sources;
  return { source, sha };
}

function uniqueRows(rows, label) {
  requireInput(Array.isArray(rows) && rows.length > 0, "missing " + label);
  const map = new Map();
  for (const row of rows) {
    requireInput(identifier(row?.id), "missing id in " + label);
    requireInput(!map.has(row.id), "duplicate " + label + " id: " + row.id);
    map.set(row.id, row);
  }
  return map;
}

function productionGraph(metadata, repoRoot, rfSource) {
  requireInput(metadata?.version === 1, "unsupported Cargo metadata format");
  requireInput(metadata.workspace_root === repoRoot, "unexpected Cargo workspace root");
  requireInput(Array.isArray(metadata.workspace_members) && metadata.workspace_members.length > 0,
    "missing workspace members");
  const packages = uniqueRows(metadata.packages, "packages");
  const resolved = uniqueRows(metadata.resolve?.nodes, "resolve.nodes");
  const workspace = new Set(metadata.workspace_members);
  requireInput(workspace.size === metadata.workspace_members.length, "duplicate workspace member");
  for (const id of workspace) {
    requireInput(resolved.has(id) && packages.get(id)?.source === null,
      "unknown or non-local workspace member: " + id);
  }

  const rf = [];
  const sv = new Set(workspace);
  const edges = new Map();
  let normal = 0;
  let devOnly = 0;
  let buildOnly = 0;
  for (const [id, node] of resolved) {
    const pkg = packages.get(id);
    requireInput(pkg && (pkg.source === null || identifier(pkg.source)),
      "missing package or source for: " + id);
    const owner = ownedGitSource(pkg.source);
    if (owner?.repo === "ruviform") {
      requireInput(pkg.source === rfSource, "resolved Ruviform source differs from Cargo.lock");
      rf.push(id);
    } else if (owner?.repo === "synvelis") {
      sv.add(id);
    }

    requireInput(Array.isArray(node.deps), "missing resolved deps for: " + id);
    const kindsByTarget = new Map();
    for (const dep of node.deps) {
      requireInput(resolved.has(dep?.pkg) && packages.has(dep.pkg),
        "unknown resolved dependency from: " + id);
      requireInput(Array.isArray(dep.dep_kinds) && dep.dep_kinds.length > 0,
        "missing dependency kinds: " + id + " -> " + dep.pkg);
      const kinds = kindsByTarget.get(dep.pkg) ?? new Set();
      for (const kind of dep.dep_kinds) {
        requireInput(kind && [null, "dev", "build"].includes(kind.kind) &&
          (kind.target === null || identifier(kind.target)),
          "unknown dependency kind or target: " + id + " -> " + dep.pkg);
        kinds.add(kind.kind);
      }
      kindsByTarget.set(dep.pkg, kinds);
    }

    const next = [];
    for (const [pkgId, kinds] of kindsByTarget) {
      if (kinds.has(null)) {
        next.push(pkgId);
        normal += 1;
      } else {
        // One non-normal pair can contribute to both excluded buckets.
        if (kinds.has("dev")) devOnly += 1;
        if (kinds.has("build")) buildOnly += 1;
      }
    }
    edges.set(id, next.sort());
  }
  requireInput(rf.length > 0, "no resolved packages from the locked Ruviform origin");
  return {
    rf: rf.sort(), sv, edges, normal, devOnly, buildOnly,
  };
}

function pathTo(previous, last) {
  const path = [];
  for (let at = last; at !== null; at = previous.get(at)) path.push(at);
  return path.reverse();
}

// Multi-source BFS with code-unit lexical order gives one reproducible shortest
// witness even when Cargo changes the order it serializes rows.
function shortestReverse({ rf, sv, edges }) {
  const queue = [...rf];
  const previous = new Map(rf.map((id) => [id, null]));
  for (let i = 0; i < queue.length; i += 1) {
    for (const next of edges.get(queue[i])) {
      if (previous.has(next)) continue;
      previous.set(next, queue[i]);
      if (sv.has(next)) return pathTo(previous, next);
      queue.push(next);
    }
  }
  return null;
}

function shortestCycle(edges) {
  // Most graphs are acyclic. Avoid a BFS from every package in that case.
  const incoming = new Map([...edges.keys()].map((id) => [id, 0]));
  for (const nexts of edges.values()) {
    for (const next of nexts) incoming.set(next, incoming.get(next) + 1);
  }
  const free = [...incoming].filter(([, degree]) => degree === 0).map(([id]) => id);
  for (let i = 0; i < free.length; i += 1) {
    for (const next of edges.get(free[i])) {
      const degree = incoming.get(next) - 1;
      incoming.set(next, degree);
      if (degree === 0) free.push(next);
    }
  }

  let shortest = null;
  const remaining = [...incoming].filter(([, degree]) => degree > 0).map(([id]) => id).sort();
  for (const start of remaining) {
    const queue = [start];
    const previous = new Map([[start, null]]);
    search: for (let i = 0; i < queue.length; i += 1) {
      const id = queue[i];
      for (const next of edges.get(id)) {
        if (next === start) {
          const path = [...pathTo(previous, id), start];
          if (shortest === null || path.length < shortest.length) shortest = path;
          break search;
        }
        if (incoming.get(next) === 0 || previous.has(next)) continue;
        previous.set(next, id);
        queue.push(next);
      }
    }
  }
  return shortest;
}

export function inspectDependencies(metadata, lockfile, repoRoot) {
  const lock = ruviformLockSource(lockfile);
  const graph = productionGraph(metadata, repoRoot, lock.source);
  const violations = [];
  const reverse = shortestReverse(graph);
  const cycle = shortestCycle(graph.edges);
  if (reverse) violations.push({ kind: "reverse-path", path: reverse });
  if (cycle) violations.push({ kind: "production-cycle", path: cycle });
  return {
    kind: violations.length ? "policy-failure" : "pass",
    ruviformRev: lock.sha,
    packages: graph.edges.size,
    normal: graph.normal,
    devOnly: graph.devOnly,
    buildOnly: graph.buildOnly,
    violations,
  };
}

export function runCheck({ repoRoot = ROOT, exec = execFileSync, read = readFileSync } = {}) {
  let operation = "workspace root";
  try {
    const cwd = realpathSync(repoRoot);
    const options = {
      cwd, encoding: "utf8", timeout: 45_000, maxBuffer: 64 * 1024 * 1024,
      stdio: ["ignore", "pipe", "pipe"],
    };
    operation = "git HEAD";
    const revision = exec("git", ["rev-parse", "--verify", "HEAD"], options).trim();
    requireInput(COMMIT.test(revision), "invalid Git HEAD revision");
    operation = "read Cargo.lock";
    const lockfile = read(join(cwd, "Cargo.lock"), "utf8");
    operation = "locked Linux Cargo metadata";
    const metadata = JSON.parse(exec("cargo", META_ARGS, options));
    operation = "validate resolved graph";
    return { ...inspectDependencies(metadata, lockfile, cwd), revision, target: TARGET };
  } catch (error) {
    const detail = error.stderr?.trim() || error.message;
    return { kind: "infra-failure", operation, detail: detail.slice(0, 2000) };
  }
}

if (import.meta.main) {
  const result = runCheck();
  if (result.kind === "infra-failure") {
    process.stderr.write("check-production-deps: infrastructure failure (" +
      result.operation + "): " + result.detail + "\n");
    process.exitCode = 2;
  } else {
    const report = result.kind === "pass" ? process.stdout : process.stderr;
    report.write("check-production-deps: " + result.kind + " at Synvelis HEAD " +
      result.revision + ", Ruviform " + result.ruviformRev + ", " + result.target +
      " default features (" + result.packages + " packages, " + result.normal +
      " normal edges, excluded dev=" + result.devOnly + " build=" + result.buildOnly + ")\n");
    for (const violation of result.violations) {
      report.write("  " + violation.kind + ": " + violation.path.join("\n    -> ") + "\n");
    }
    if (result.kind === "policy-failure") process.exitCode = 1;
  }
}
