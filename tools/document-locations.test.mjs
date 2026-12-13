import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import test from "node:test";

const legacy = new Set();

// Inspect directory components, not extensions or substrings in names
// like plan.md, planet, raw-plan-injection or an archive.rs module.
const reserved = /^(?:plans?|planning|archives?|archived|計画|実装計画|アーカイブ)$/u;
const token = /(?:^(?:plans?|planning|archives?|archived)[._ -]|[._ -](?:plans?|planning|archives?|archived)$)/u;

function blocked(path, allowed, gitlink = false) {
  if (allowed.has(path)) return false;
  const parts = path.split("/");
  if (!gitlink) parts.pop();
  return parts.some((component) => {
    const key = component.normalize("NFKC").trim().toLowerCase();
    return reserved.test(key) || token.test(key);
  });
}

test("reject new planning and archival directories in the Git index", () => {
  // Works in a shallow CI checkout, with initial commits, and for
  // staged moves. Neither a merge base nor untracked files are needed.
  const records = execFileSync("git", ["ls-files", "--stage", "-z"], {
    cwd: resolve(import.meta.dirname, ".."),
    maxBuffer: 32 * 1024 * 1024,
    encoding: "utf8",
  });
  const failures = [];
  for (const record of records.split("\0")) {
    if (!record) continue;
    const path = record.slice(record.indexOf("\t") + 1);
    if (blocked(path, legacy, record.startsWith("160000 "))) failures.push(path);
  }
  assert.deepEqual(failures, [], "Use Issues for plans and Git history for archives: " + failures.join(", "));
});

test("the boundary is case-insensitive and path-specific, including moves", () => {
  const base = new Set(["docs/plans/existing.md"]);
  for (const path of [
    "docs/plans/new.md", "docs/Plans/existing.md", "ArChIvE/no-extension",
    "team/implementation-plans/Q1.yaml", "docs/2025-archives/old.rs",
    "notes/Planning/June.md", "archive-2024/wip.png",
    "docs/実装計画/new.txt", "docs/アーカイブ/saved.md",
  ]) {
    assert.equal(blocked(path, base), true, path);
  }
  assert.equal(blocked("docs/archives", base, true), true);
  for (const path of [
    "docs/plans/existing.md", "docs/adr/plan.md", "src/archive.rs",
    "ui/planet/View.tsx", "src/planner/mod.rs", "tests/raw-plan-injection/test.rs",
    "src/storage/archiver.rs", "docs/reference/readme.md",
  ]) {
    assert.equal(blocked(path, base), false, path);
  }
});
