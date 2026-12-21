import assert from "node:assert/strict";
import { test } from "node:test";
import { resolvePrScope } from "./pr-scope.mjs";

const names = ["engine", "math", "unused", "storage", "model", "synvelis-app", "synvelis-recording", "view"];
const metadata = (root = "/workspace") => {
  const folder = (name) => root + "/crates/" + name;
  const dep = (name, kind, rename) => ({ name, kind, rename, path: folder(name), source: null });
  const dependencies = {
    view: [dep("engine", "dev", "renamed_engine")],
    "synvelis-app": [dep("view", "build")],
    "synvelis-recording": [dep("storage", null)],
  };
  return {
    workspace_root: root,
    workspace_members: names.map((name) => "id:" + name),
    packages: names.map((name) => ({
      id: "id:" + name, name, manifest_path: folder(name) + "/Cargo.toml", dependencies: dependencies[name] ?? [],
    })),
  };
};
const resolve = (changedFiles, graph = metadata(), mode = "adaptive") =>
  resolvePrScope({ mode, changedFiles, metadata: graph });

test("path/rename dev and build edges drive transitive verification and native needs", () => {
  const r = resolve(["crates/engine/src/lib.rs"]);
  assert.deepEqual(r.packages, ["engine", "synvelis-app", "view"]);
  assert.equal(r.needGpui, true);
  assert.equal(r.needAlsa, true);
  const pure = resolve(["crates/math/src/lib.rs"]);
  assert.deepEqual(pure.packages, ["math"]);
  assert.equal(pure.needAlsa, false);
  assert.equal(pure.needGpui, false);
  assert.equal(resolve(["crates/storage/src/lib.rs"]).needAlsa, true);
});

test("malformed file lists, unknown roots and broad impact always become full", () => {
  for (const files of [[], null, ["../outside"], ["crates/math/../sibling"], ["notes\n.md"], ["Cargo.lock"],
    ["Cargo.toml"], ["mise.toml"], ["mise.ci.lock"], ["new-build/config.bzl"], ["fixtures/dsp/raw.csv"], ["crates/unknown/build.rs"]]) {
    assert.equal(resolve(files).mode, "full");
  }
  assert.equal(resolve(["engine", "unused", "math"].map((n) => "crates/" + n + "/src/lib.rs")).reason,
    "workspace-majority");
  assert.equal(resolve([], undefined, "mq-full").mode, "full");
});

test("lost graph identity cannot silently narrow scope", () => {
  const base = metadata();
  assert.equal(resolve(["crates/math/src/lib.rs"], { ...base, packages: base.packages.slice(1) }).mode, "full");
  const bad = metadata();
  const view = bad.packages.find((pkg) => pkg.name === "view");
  view.dependencies[0].path = null;
  assert.equal(resolve(["crates/engine/src/lib.rs"], bad).reason, "workspace-edge-without-path");
});

test("Windows metadata path identity accepts Git slash paths and normalizes case", () => {
  const win = metadata("C:\\Repo");
  assert.deepEqual(resolve(["CRATES/engine/src/lib.rs"], win).packages, ["engine", "synvelis-app", "view"]);
});
