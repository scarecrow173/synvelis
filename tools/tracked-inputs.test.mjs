import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import test from "node:test";

const root = resolve(import.meta.dirname, "..");
const tracked = new Set(
  execFileSync("git", ["ls-files", "--cached", "-z"], {
    cwd: root,
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
  }).split("\0").filter(Boolean),
);

test("reproducible tool and product inputs stay tracked", () => {
  for (const file of ["mise.lock", "apm.lock.yaml", "Cargo.lock", "ui/package-lock.json"]) {
    assert.ok(tracked.has(file), "missing from Git index: " + file);
  }
});

// .worktreeinclude lists local-only paths copied into a new worktree.
// A blanket ban on all ignored files would also discard archived test logs.
const local = readFileSync(resolve(root, ".worktreeinclude"), "utf8")
  .split(/\r?\n/)
  .map((s) => s.trim())
  .filter((s) => s && !s.startsWith("#"));

function generated(path) {
  if (/(^|\/)(apm_modules|\.serena)(\/|$)/.test(path)) return true;
  if (path.startsWith(".agents/skills/verify-synvelis/")) return false;
  if (path === "crates/synvelis-app/frontend/dist/.gitkeep") return false;
  if (path.startsWith("ui/node_modules/")) return true;
  return local.some((entry) => entry.endsWith("/")
    ? path.startsWith(entry) || path === entry.slice(0, -1)
    : path === entry);
}

test("local-only worktree artifacts stay out of the Git index", () => {
  assert.deepEqual([...tracked].filter(generated), []);
});

test("the generated-path boundary retains authored and historical inputs", () => {
  for (const path of [
    "nested/apm_modules/pkg/package.json",
    ".serena/state",
    ".agents/skills/deployed/SKILL.md",
    ".github/agents/generated.md",
    ".codex/prompts/generated.md",
    "ui/vendor/ruviform/REV",
    "ui/vendor",
    "crates/synvelis-app/frontend/dist/bundle.js",
    "ui/node_modules/pkg/index.js",
  ]) {
    assert.ok(generated(path), path);
  }
  for (const path of [
    ".agents/skills/verify-synvelis/SKILL.md",
    "crates/synvelis-app/frontend/dist/.gitkeep",
    ".mise/locks/dependency.json",
    ".env.example",
    "evidence/sv122/result.log",
    ".github/workflows/ci.yml",
    "ui/vendor-readme.md",
  ]) {
    assert.ok(!generated(path), path);
  }
});
