import { test } from "node:test";
import assert from "node:assert/strict";
import { fixturePath, lockedRevision, tim04TestArgs } from "./run-tim04.mjs";

const rev = "caab211" + "b".repeat(33);
const repository = "git+https://github.com/scarecrow173/ruviform.git#";
const lock = 'source = "' + repository + rev + '"\r\n';
const crate = "ruviform-plugin-test-vst3";
const stem = crate.replaceAll("-", "_");
const source = "/cargo/git/checkouts/ruviform-a01c8/" + rev.slice(0, 7) + "/crates/" + crate + "/src/lib.rs";
function fixture(path) {
  return {
    package_id: repository + crate + "@0.1.0",
    target: { name: stem, crate_types: ["rlib", "cdylib"], src_path: source },
    filenames: ["/tmp/a.rlib", path],
  };
}

test("exact locked fixture is independent of target directory layout", () => {
  assert.equal(lockedRevision(lock + lock), rev);
  for (const [os, filename] of [["linux","lib" + stem + ".so"],["win32",stem + ".dll"],["darwin","lib" + stem + ".dylib"]]) {
    const path = os === "win32" ? "C:\\cargo team\\build\\hash\\out\\" + filename : "/cargo team/build/hash/out/" + filename;
    const msg = fixture(path);
    if (os === "win32") msg.target.src_path = source.replaceAll("/", "\\");
    assert.equal(fixturePath([msg], rev, "vst3", os), path);
  }
});

test("reject absent, ambiguous, wrong-crate, stale and foreign builds", () => {
  const msg = fixture("/profile/lib" + stem + ".so");
  assert.throws(() => lockedRevision(""));
  assert.throws(() => lockedRevision(lock + lock.replace(rev, "1".repeat(40))));
  for (const messages of [[], [msg,msg], [fixture("/profile/other.so")], [{...msg,package_id:"foreign"}],
    [{...msg,target:{...msg.target,src_path:source.replace("caab211","f55f111")}}],
    [{...msg,target:{...msg.target,src_path:source.replace(crate,"different")}}]]) {
    assert.throws(() => fixturePath(messages, rev, "vst3", "linux"));
  }
});

test("legacy offline lane excludes opt-in generic runner cases", () => {
  const args = tim04TestArgs("offline");
  assert.deepEqual(args.slice(2, 6), ["-p", "synvelis-render", "--test", "tim04_offline_export_l1"]);
  assert.deepEqual(args.slice(-4), ["--skip", "tail_gate::", "--skip", "preset_attach::"]);
  assert.equal(args.filter(arg => arg === "--skip").length, 2);
  assert(!tim04TestArgs("l1").includes("--skip"));
  assert(!tim04TestArgs("real").includes("--skip"));
});

test("private artifact copies are byte-identical and basename-preserving", async () => {
  const { copyArtifactsPrivate, sha256File } = await import("./run-tim04.mjs");
  const { writeFileSync } = await import("node:fs");
  const { join } = await import("node:path");
  const { mkdtempTestTmp } = await import("./test-tmp.mjs");
  const sourceDir = mkdtempTestTmp("synvelis-copy-test-src-");
  const source = join(sourceDir, "runner.exe");
  writeFileSync(source, "locked-build-bytes");
  const { dir, copies } = copyArtifactsPrivate([source]);
  assert.notEqual(dir, sourceDir);
  const copy = copies.get(source);
  assert(copy.endsWith("runner.exe"));
  assert.notEqual(copy, source);
  assert.equal(sha256File(copy), sha256File(source));
  assert.throws(() => copyArtifactsPrivate([]), /expected executables/u);
});
