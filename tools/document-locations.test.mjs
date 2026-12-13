import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import test from "node:test";

// Exact paths only, never a blanket folder exemption. Remove with the
// pre-existing planning files once their work is accounted for (#1022).
const legacy = new Set([
  "docs/plans/cb-06-strip-render-cache.md",
  "docs/plans/ctl-02-canonical-persistence.md",
  "docs/plans/ctl-02-dynamic-param-mutation.md",
  "docs/plans/ctl-02-param-snapshot-consumer.md",
  "docs/plans/ctl-02-readonly-real-fixture.md",
  "docs/plans/pc-c4-clip-input-rt-alloc.md",
  "docs/plans/pc-c4-l1-control-wire.md",
  "docs/plans/pc-c4-l1-real-abi-binding.md",
  "docs/plans/pc-c4-l1-rt-contract.md",
  "docs/plans/pc-c4-l1-typed-rejects.md",
  "docs/plans/rcp-05-branch-render-view.md",
  "docs/plans/rcp-05-dependency-precision.md",
  "docs/plans/render-policy-vcs-diff.md",
  "docs/plans/sv28-obs-noninterference-oracle.md",
  "docs/plans/tim-01-ppqn-input.md",
  "docs/plans/tim-01-ppqn-widget.md",
  "docs/plans/tim-03-capability-matrix.md",
  "docs/plans/tim-03-dynamic-musical-transport.md",
  "docs/plans/tim-03-dynamic-tempo-matrix.md",
  "docs/plans/tim-03-dynamic-tempo-undo-redo.md",
  "docs/plans/tim-03-frame-boundary-matrix.md",
  "docs/plans/tim-03-instrument-transport-oracle.md",
  "docs/plans/tim-03-l1-out-of-process-hosting.md",
  "docs/plans/tim-03-production-musical-transport.md",
  "docs/plans/tim-03-transport-application.md",
  "docs/plans/tim-04-history-manifest-correlation.md",
  "docs/plans/tim-04-l1-state-fault.md",
  "docs/plans/tim-04-offline-export.md",
  "docs/plans/tim-04-permission-matrix.md",
  "docs/plans/tim-04-rcp01-state-projection.md",
  "docs/plans/tim-04-restore-admission.md",
  "docs/plans/tim-04-vcs-history-manifest-correlation.md",
  "docs/plans/vcs-06-render-policy-matrix.md"
]);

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
