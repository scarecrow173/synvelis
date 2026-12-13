import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";

const git = "git+https://github.com/scarecrow173/ruviform.git";
const sha = "a".repeat(40);
const other = "b".repeat(40);
const canonical = git + "#" + sha;

function run(t, sources, { rev, host, requireVendor = false, unnamedIndex = -1 } = {}) {
  const root = mkdtempSync(join(tmpdir(), "synvelis-lock-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const cli = join(root, "tools", "check-ruviform-rev.mjs");
  mkdirSync(dirname(cli));
  copyFileSync(new URL("./check-ruviform-rev.mjs", import.meta.url), cli);
  const packages = sources.map((source, i) => [
    "[[package]]",
    i === unnamedIndex ? "" : 'name = "ruviform-example-' + i + '"',
    'version = "1.0.0"',
    'source = "' + source + '"',
    "",
  ].join("\r\n"));
  writeFileSync(join(root, "Cargo.lock"), "version = 4\r\n\r\n" + packages.join("\r\n"));
  if (rev !== undefined) {
    const file = join(root, "ui/vendor/ruviform/REV");
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, rev + "\n");
  }
  if (host !== undefined) {
    const file = join(root, "crates/synvelis-app/frontend/dist/synvelis-assets.json");
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, JSON.stringify({ host }));
  }
  const args = requireVendor ? [cli, "--require-vendor"] : [cli];
  const result = spawnSync(process.execPath, args, { cwd: dirname(cli), encoding: "utf8" });
  assert.ifError(result.error);
  return result;
}

test("count the exact Git origin, not a package-name prefix or a similar URL", (t) => {
  const result = run(t, [
    "registry+https://github.com/rust-lang/crates.io-index",
    "git+https://example.org/scarecrow173/ruviform.git#" + other,
    git + "x#" + other,
    canonical,
    canonical,
  ], { rev: sha, host: sha, requireVendor: true });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, "check-ruviform-rev: resolved " + sha +
    " (2 lockfile sources, lockfile-primary, REV match)\n");
});

for (const selector of ["rev=" + sha, "branch=main", "tag=v1"]) {
  test("reject explicit " + selector.split("=")[0] + " even alongside a matching lock", (t) => {
    const result = run(t, [canonical, git + "?" + selector + "#" + sha]);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /default branch/);
    assert.equal(result.stdout, "");
  });
}

test("a missing package name cannot hide an explicit selector", (t) => {
  const result = run(t, [canonical, git + "?tag=v1#" + sha], { unnamedIndex: 1 });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /default branch/);
});

test("retain lock, vendor and manifest failure paths", (t) => {
  for (const [sources, options, expected] of [
    [[], {}, /no ruviform/],
    [[canonical, git + "#bad"], {}, /fragment/],
    [[canonical, git + "#" + other], {}, /divergent/],
    [[canonical], { requireVendor: true }, /REV is missing/],
    [[canonical], { rev: other }, /vendor REV/],
    [[canonical], { host: other }, /manifest host/],
  ]) {
    const result = run(t, sources, options);
    assert.equal(result.status, 1);
    assert.match(result.stderr, expected);
  }
});
