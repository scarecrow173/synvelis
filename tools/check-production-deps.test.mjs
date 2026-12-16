import assert from "node:assert/strict";
import { realpathSync } from "node:fs";
import { resolve } from "node:path";
import { test } from "node:test";
import { inspectDependencies, runCheck } from "./check-production-deps.mjs";

const ROOT = realpathSync(resolve(import.meta.dirname, ".."));
const REV = "1fd369a85a2c30eb5c397f819c25aa022bfc8acd";
const HEAD = "bae27ae215d75568d2fadd6f0f252dcaee12b2f7";
const RF = "git+https://github.com/scarecrow173/ruviform.git#" + REV;
const SV = "git+https://github.com/scarecrow173/synvelis.git?rev=" + HEAD + "#" + HEAD;
const OTHER = "git+https://github.com/acme/synvelis.git#" + HEAD;
const LOCK = 'version = 4\n\n[[package]]\nname = "ruviform"\nsource = "' + RF + '"\n';
const NORMAL = { kind: null, target: null };
const DEV = { kind: "dev", target: null };
const BUILD = { kind: "build", target: null };

// Use opaque IDs, and deliberately lie with names: only the source/member
// identity may classify packages, never the display name or dependency alias.
function fixture() {
  return {
    version: 1,
    workspace_root: ROOT,
    workspace_members: ["sv-local"],
    packages: [
      { id: "sv-local", name: "product", source: null },
      { id: "rf-A", name: "shared", source: RF },
      { id: "rf-B", name: "shared", source: RF },
      { id: "first-hop", name: "synvelis", source: OTHER },
      { id: "other-hop", name: "synvelis", source: "registry+https://example.com/index" },
      { id: "sv-from-git", name: "helper", source: SV },
    ],
    resolve: {
      nodes: ["sv-local", "rf-A", "rf-B", "first-hop", "other-hop", "sv-from-git"].map(
        (id) => ({ id, deps: [] }),
      ),
    },
  };
}

function edge(data, from, to, depKinds = [NORMAL]) {
  data.resolve.nodes.find(({ id }) => id === from).deps.push({
    name: "an_alias", pkg: to, dep_kinds: depKinds,
  });
}
function check(data, lock = LOCK) {
  return inspectDependencies(data, lock, ROOT);
}

test("format-v1 fixture: only resolved normal edges count", () => {
  const data = fixture();
  edge(data, "sv-local", "rf-A");
  edge(data, "rf-A", "rf-B", [{ kind: null, target: "cfg(unix)" }]);
  // Full platform/optional declarations in packages are not part of resolve.
  data.packages[1].dependencies = [{ name: "product", kind: null, target: "cfg(windows)" }];
  const result = check(data);
  assert.equal(result.kind, "pass");
  assert.equal(result.normal, 2);
  assert.deepEqual(result.violations, []);
  assert.equal(result.ruviformRev, REV);
});

test("shortest reverse witness is independent of row and edge order", () => {
  const data = fixture();
  edge(data, "rf-A", "other-hop");
  edge(data, "rf-A", "first-hop");
  edge(data, "rf-B", "first-hop");
  edge(data, "first-hop", "sv-from-git");
  edge(data, "other-hop", "sv-local");
  const witness = [{ kind: "reverse-path", path: ["rf-A", "first-hop", "sv-from-git"] }];
  assert.deepEqual(check(data).violations, witness);
  data.resolve.nodes.reverse();
  data.packages.reverse();
  data.resolve.nodes.find(({ id }) => id === "rf-A").deps.reverse();
  assert.deepEqual(check(data).violations, witness);
  edge(data, "rf-B", "sv-local");
  assert.deepEqual(check(data).violations, [
    { kind: "reverse-path", path: ["rf-B", "sv-local"] },
  ]);
});

test("renames, same names, another repository, and an unrelated local path are not owners", () => {
  const data = fixture();
  data.packages.push({ id: "other-path", name: "synvelis-project", source: null });
  data.resolve.nodes.push({ id: "other-path", deps: [] });
  edge(data, "rf-A", "first-hop");
  edge(data, "rf-A", "other-hop");
  edge(data, "rf-A", "other-path");
  assert.equal(check(data).kind, "pass");
  // Same package name and opaque graph ID, but a true canonical Git origin.
  data.packages.find(({ id }) => id === "first-hop").source =
    "git+ssh://git@github.com/Scarecrow173/Synvelis#" + HEAD;
  assert.deepEqual(check(data).violations, [
    { kind: "reverse-path", path: ["rf-A", "first-hop"] },
  ]);
});

test("dev/build-only reverse edges are excluded; mixed edge is normal once", () => {
  const data = fixture();
  edge(data, "sv-local", "rf-A");
  edge(data, "rf-A", "sv-local", [DEV, BUILD]);
  edge(data, "rf-A", "sv-from-git", [BUILD]);
  let result = check(data);
  assert.equal(result.kind, "pass");
  assert.equal(result.normal, 1);
  assert.equal(result.devOnly, 1);
  assert.equal(result.buildOnly, 2);
  edge(data, "rf-A", "sv-local", [NORMAL, DEV]);
  result = check(data);
  assert.equal(result.normal, 2);
  assert.equal(result.devOnly, 0);
  assert.equal(result.buildOnly, 1);
  assert.deepEqual(result.violations, [
    { kind: "reverse-path", path: ["rf-A", "sv-local"] },
    { kind: "production-cycle", path: ["rf-A", "sv-local", "rf-A"] },
  ]);
});

test("synthetic normal cycles: stable shortest witness even outside the two owners", () => {
  const data = fixture();
  edge(data, "rf-A", "rf-B");
  edge(data, "rf-B", "rf-A");
  edge(data, "rf-B", "first-hop");
  edge(data, "first-hop", "other-hop");
  edge(data, "other-hop", "first-hop");
  assert.deepEqual(check(data).violations, [
    { kind: "production-cycle", path: ["first-hop", "other-hop", "first-hop"] },
  ]);
  data.resolve.nodes.reverse();
  assert.deepEqual(check(data).violations, [
    { kind: "production-cycle", path: ["first-hop", "other-hop", "first-hop"] },
  ]);
  edge(data, "other-hop", "other-hop");
  assert.deepEqual(check(data).violations, [
    { kind: "production-cycle", path: ["other-hop", "other-hop"] },
  ]);
});

test("a missing, mismatched, or ambiguous canonical lock pin cannot pass", () => {
  const data = fixture();
  assert.throws(() => check(data, ""), /canonical Ruviform source/);
  assert.throws(() => check(data, LOCK.replace(REV, HEAD)), /differs from Cargo\.lock/);
  assert.throws(
    () => check(data, LOCK + LOCK.replace(REV, HEAD)),
    /one canonical Ruviform source/,
  );
  for (const pkg of data.packages) {
    if (pkg.source === RF) pkg.source = "git+https://github.com/acme/ruviform.git#" + REV;
  }
  assert.throws(() => check(data), /no resolved packages/);
});

test("malformed metadata cannot turn into an empty successful graph", () => {
  const invalid = [
    [(data) => { data.workspace_root = "/different/root"; }, /workspace root/],
    [(data) => { data.workspace_members.push("missing"); }, /workspace member/],
    [(data) => { data.version = 2; }, /metadata format/],
    [(data) => { data.resolve = null; }, /resolve\.nodes/],
    [(data) => { data.resolve.nodes.push(data.resolve.nodes[0]); }, /duplicate/],
    [(data) => { data.packages.shift(); }, /workspace member/],
    [(data) => edge(data, "rf-A", "unresolved"), /unknown resolved dependency/],
    [(data) => edge(data, "rf-A", "rf-B", []), /missing dependency kinds/],
    [(data) => edge(data, "rf-A", "rf-B", [{ kind: "typo", target: null }]),
      /unknown dependency kind/],
    [(data) => edge(data, "rf-A", "rf-B", [{ kind: null }]), /unknown dependency kind or target/],
  ];
  for (const [mutate, expected] of invalid) {
    const data = fixture();
    mutate(data);
    assert.throws(() => check(data), expected);
  }
});

test("CLI runner locks the Linux platform and distinguishes command failure from policy", () => {
  const calls = [];
  const data = fixture();
  const successful = {
    repoRoot: ROOT,
    exec(tool, args, options) {
      calls.push({ tool, args });
      assert.equal(options.cwd, ROOT);
      return tool === "git" ? HEAD + "\n" : JSON.stringify(data);
    },
    read() { return LOCK; },
  };
  const pass = runCheck(successful);
  assert.equal(pass.kind, "pass");
  assert.equal(pass.revision, HEAD);
  assert.equal(pass.target, "x86_64-unknown-linux-gnu");
  assert.deepEqual(calls, [
    { tool: "git", args: ["rev-parse", "--verify", "HEAD"] },
    { tool: "cargo", args: ["metadata", "--locked", "--offline", "--format-version", "1",
      "--filter-platform", "x86_64-unknown-linux-gnu"] },
  ]);
  edge(data, "rf-A", "sv-local");
  assert.equal(runCheck(successful).kind, "policy-failure");
  assert.deepEqual(runCheck({
    ...successful,
    exec(tool) {
      if (tool === "git") return HEAD + "\n";
      throw Object.assign(new Error("exit 101"), { stderr: "Cargo refused dependency graph\n" });
    },
  }), {
    kind: "infra-failure", operation: "locked Linux Cargo metadata",
    detail: "Cargo refused dependency graph",
  });
  const invalid = runCheck({ ...successful, exec: (tool) => tool === "git" ? HEAD : "{" });
  assert.equal(invalid.kind, "infra-failure");
  assert.equal(invalid.operation, "locked Linux Cargo metadata");
});

test("exhaustive four-node graphs agree with an independent distance oracle", () => {
  const ids = ["rf-A", "sv-local", "first-hop", "other-hop"];
  const links = ids.flatMap((_, i) =>
    ids.flatMap((__, j) => (i === j ? [] : [[i, j]])));
  for (let mask = 0; mask < 2 ** links.length; mask += 1) {
    const data = fixture();
    const distances = ids.map(() => ids.map(() => Infinity));
    links.forEach(([i, j], k) => {
      if (mask & (1 << k)) {
        edge(data, ids[i], ids[j]);
        distances[i][j] = 1;
      }
    });
    for (const k of ids.keys()) {
      for (const i of ids.keys()) {
        for (const j of ids.keys()) {
          distances[i][j] = Math.min(distances[i][j], distances[i][k] + distances[k][j]);
        }
      }
    }
    const result = check(data);
    const find = (kind) => result.violations.find((row) => row.kind === kind)?.path;
    const reverse = find("reverse-path");
    const cycle = find("production-cycle");
    const length = (path) => path ? path.length - 1 : Infinity;
    assert.equal(length(reverse), distances[0][1], "shortest reverse, mask " + mask);
    assert.equal(length(cycle), Math.min(...ids.map((_, i) => distances[i][i])),
      "shortest cycle, mask " + mask);
    const witnessEdges = new Set(links.filter((_, k) => mask & (1 << k))
      .map(([i, j]) => ids[i] + ":" + ids[j]));
    for (const path of [reverse, cycle].filter(Boolean)) {
      for (let i = 1; i < path.length; i += 1) {
        assert.ok(witnessEdges.has(path[i - 1] + ":" + path[i]), "unresolved witness edge");
      }
    }
  }
});
