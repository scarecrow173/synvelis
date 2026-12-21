import assert from "node:assert/strict";
import { test } from "node:test";
import { localTestSize, readPreflightChanges } from "./preflight.mjs";
const pinned = "a".repeat(40);
const git = (paths, untracked, base = pinned, { index = "", worktree = "" } = {}) => (_, args) => {
  switch (args[0]) {
    case "merge-base": return base + "\n";
    case "diff":
      if (args.at(-2) === "HEAD") { assert.ok(args.includes("--cached")); return index; }
      if (args.at(-2) === "--no-renames") { assert.ok(!args.includes("--cached")); return worktree; }
      assert.equal(args.at(-2), pinned);
      return args.includes("--cached") ? paths.replace("crates/a/src/lib.rs", "crates/c/src/lib.rs") : paths;
    case "ls-files": assert.ok(args.includes("--exclude-standard")); return untracked;
    default: throw new Error("unexpected invocation");
  }
};
test("preflight scopes against origin/main ancestry and includes unstaged, staged and untracked Rust paths", () => {
  const actual = readPreflightChanges({ exec: git("crates/a/src/lib.rs\0", "crates/b/src/lib.rs\0crates/a/src/lib.rs\0") });
  assert.equal(actual.base, pinned);
  assert.equal(actual.mode, "adaptive");
  assert.deepEqual(actual.paths, ["crates/a/src/lib.rs", "crates/b/src/lib.rs", "crates/c/src/lib.rs"]);
});
test("missing ancestry, incomplete paths and recipe/manifests/compiled assets select Full", () => {
  for (const paths of ["Cargo.lock\0", "crates/a/build.rs\0", "crates/a/src/cfg.rs\0\n", "crates/a/golden/shape.rs\0",
    "crates/a/src/layout.json\0", "crates/a/Cargo.toml\0", ""]) {
    assert.equal(readPreflightChanges({ exec: git(paths, "") }).mode, "full", paths);
  }
  assert.equal(readPreflightChanges({ exec: git("crates/a/src/lib.rs\0", "", "bad") }).mode, "full");
});
test("line and count thresholds are advisory; fixture/golden/LFS data are excluded", () => {
  const file = { path: "crates/a/src/lib.rs", before: "fn live() {}\n",
    after: "fn live() {}\n" + "#[cfg(test)]\n" + "let value = 5;\n".repeat(400) };
  assert.equal(localTestSize([file]).warning, true);
  assert.equal(localTestSize([{ ...file, after: file.after.replace("let value = 5;\n", "") }]).warning, false);
  assert.equal(localTestSize([{ ...file, after: "#[test]\n".repeat(21) }]).warning, true);
  assert.equal(localTestSize([{ ...file, path: "crates/a/golden/fixture.rs" }]).warning, false);
  assert.equal(localTestSize([{ ...file, after: "version https://git-lfs.github.com/spec/v1\n" + file.after }]).warning, false);
});

test("preflight must not certify different staged bytes or a recreated staged deletion", () => {
  const path = "crates/a/src/lib.rs";
  const rawPath = path + "\0";
  for (const [unstaged, added] of [[rawPath, ""], ["", rawPath]]) {
    const actual = readPreflightChanges({exec: git("", added, pinned, {index: rawPath, worktree: unstaged})});
    assert.equal(actual.blocked, true);
    assert.deepEqual(actual.paths, [path]);
  }
  const ok = readPreflightChanges({exec: git(rawPath, "", pinned, {index: rawPath, worktree: "crates/b/src/lib.rs\0"})});
  assert.notEqual(ok.blocked, true);
  assert.equal(ok.mode, "adaptive");
  const uncertain = readPreflightChanges({exec: () => "incomplete\n"});
  assert.equal(uncertain.blocked, true);
});
