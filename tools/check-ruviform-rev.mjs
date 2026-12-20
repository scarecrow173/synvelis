// Require one default-branch commit across every Ruviform source in Cargo.lock.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";

const REPO_ROOT = resolve(import.meta.dirname, "..");
const CARGO_LOCK = join(REPO_ROOT, "Cargo.lock");
// Match Cargo's generated source field at the repository boundary. A
// similarly named crate or a different Git host is not this dependency.
const RUVIFORM_GIT = /^source\s*=\s*"git\+https:\/\/github\.com\/scarecrow173\/ruviform\.git(?=[?#"]|$)(.*)$/;
const RESOLVED = /^#([0-9a-f]{40})"$/;

const failures = [];
const fail = (msg) => failures.push(msg);

/** Cargo.lock: resolved SHA of every ruviform git source. */
function lockfileSha() {
  const lines = readFileSync(CARGO_LOCK, "utf8").split("\n");
  const shas = new Set();
  let count = 0;
  for (const line of lines) {
    const suffix = line.trim().match(RUVIFORM_GIT)?.[1];
    if (suffix === undefined) continue;
    count += 1;
    if (suffix.startsWith("?")) {
      fail("ruviform must track the default branch; remove explicit Git selectors");
      continue;
    }
    const sha = suffix.match(RESOLVED)?.[1];
    if (sha === undefined) {
      fail("ruviform lockfile source without #<sha> fragment");
      continue;
    }
    shas.add(sha);
  }
  if (count === 0) {
    fail("no ruviform git sources in Cargo.lock");
    return { count, sha: null };
  }
  if (shas.size !== 1) {
    fail(`ruviform sources resolved to divergent SHAs: ${[...shas].join(", ")}`);
    return { count, sha: null };
  }
  return { count, sha: [...shas][0] };
}

const lock = lockfileSha();

if (failures.length > 0) {
  for (const f of failures) {
    process.stderr.write(`check-ruviform-rev: ${f}\n`);
  }
  process.exit(1);
}

process.stdout.write(`check-ruviform-rev: resolved ${lock.sha} (${lock.count} lockfile sources, lockfile-primary)\n`);
