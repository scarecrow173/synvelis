import assert from "node:assert/strict";
import { test } from "node:test";
import { localTestSize, readPreflightChanges } from "./preflight.mjs";
const pinned = "a".repeat(40);
const raw = (list, kind = "M", from = "100644", to = "100644") => list.split("\0").filter(Boolean)
  .map(path => `:${from} ${to} aaaaaaa bbbbbbb ${kind}\0${path}\0`).join("");
const git = (paths, untracked, base = pinned, { index = "", worktree = "", baseIndex, typeChanges = false } = {}) => (_, args) => {
  switch (args[0]) {
    case "merge-base": return base + "\n";
    case "diff":
      assert.ok(args.includes("--raw") && args.includes("--no-ext-diff"));
      if (args.at(-2) === "HEAD") { assert.ok(args.includes("--cached")); return index; }
      if (args.at(-2) === "--no-ext-diff") { assert.ok(!args.includes("--cached")); return worktree; }
      assert.equal(args.at(-2), pinned);
      if (args.includes("--cached") && baseIndex !== undefined) return baseIndex;
      return raw(args.includes("--cached") ? paths.replace("crates/a/src/lib.rs", "crates/c/src/lib.rs") : paths,
        typeChanges ? "T" : "M", typeChanges ? "120000" : "100644");
    case "ls-files": assert.ok(args.includes("--exclude-standard")); return untracked;
    default: throw new Error("unexpected invocation");
  }
};
const inspect = () => "file";
test("preflight scopes against origin/main ancestry and includes unstaged, staged and untracked Rust paths", () => {
  const actual = readPreflightChanges({ inspect, exec: git("crates/a/src/lib.rs\0", "crates/b/src/lib.rs\0crates/a/src/lib.rs\0") });
  assert.equal(actual.base, pinned);
  assert.equal(actual.mode, "adaptive");
  assert.deepEqual(actual.paths, ["crates/a/src/lib.rs", "crates/b/src/lib.rs", "crates/c/src/lib.rs"]);
});
test("missing ancestry, incomplete paths and recipe/manifests/compiled assets select Full", () => {
  for (const paths of ["Cargo.lock\0", "crates/a/build.rs\0", "crates/a/src/cfg.rs\0\n", "crates/a/golden/shape.rs\0",
    "crates/a/src/layout.json\0", "crates/a/Cargo.toml\0", ""]) {
    assert.equal(readPreflightChanges({ inspect, exec: git(paths, "") }).mode, "full", paths);
  }
  assert.equal(readPreflightChanges({ inspect, exec: git("crates/a/src/lib.rs\0", "", "bad") }).mode, "full");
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
    const actual = readPreflightChanges({inspect, exec: git("", added, pinned, {index: raw(rawPath), worktree: raw(unstaged)})});
    assert.equal(actual.blocked, true);
    assert.deepEqual(actual.paths, [path]);
  }
  const ok = readPreflightChanges({inspect, exec: git(rawPath, "", pinned, {index: raw(rawPath), worktree: raw("crates/b/src/lib.rs\0")})});
  assert.notEqual(ok.blocked, true);
  assert.equal(ok.mode, "adaptive");
  const uncertain = readPreflightChanges({exec: () => "incomplete\n"});
  assert.equal(uncertain.blocked, true);
});

test("ignored recreation after index deletion is blocked; a truly absent file is not an index conflict", () => {
  const path = "crates/a/src/deleted.rs";
  const exec = git("", "", pinned, { index: raw(path, "D", "100644", "000000") });
  const planted = readPreflightChanges({exec, inspect});
  assert.equal(planted.blocked, true);
  assert.deepEqual(planted.paths, [path]);
  const absent = readPreflightChanges({exec, inspect: () => "missing"});
  assert.notEqual(absent.blocked, true);
  assert.equal(absent.mode, "full");
});
test("local non-regular source and tracked Git type changes never get adaptive scope", () => {
  const file = "crates/a/src/link.rs\0";
  assert.equal(readPreflightChanges({exec: git("", file), inspect: () => "other"}).mode, "full");
  assert.equal(readPreflightChanges({exec: git(file, "", pinned, {typeChanges: true}), inspect}).mode, "full");
});

test("an already committed PR deletion cannot be masked by an ignored recreation", () => {
  const path = "crates/a/src/committed.rs";
  const exec = git("", "", pinned, { baseIndex: raw(path, "D", "100644", "000000") });
  const blocked = readPreflightChanges({exec, inspect});
  assert.equal(blocked.blocked, true);
  assert.deepEqual(blocked.paths, [path]);
  assert.match(blocked.reason, /paths removed from the PR index/);
  const absent = readPreflightChanges({exec, inspect: () => "missing"});
  assert.notEqual(absent.blocked, true);
  assert.equal(absent.mode, "full");
});
