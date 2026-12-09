// Batched cargo-fmt equivalent for large workspaces. `cargo fmt --all`
// passes every workspace target root to one rustfmt process; on Windows
// that can exceed the 32,767-character CreateProcess command-line limit
// (rust-lang/rustfmt#6934, os error 206). Read the same target roots from
// cargo metadata and invoke rustfmt in bounded batches grouped by edition.
import { execFileSync, spawnSync } from "node:child_process";
import path from "node:path";

const check = process.argv.includes("--check");
if (process.argv.length > (check ? 3 : 2)) {
  console.error("usage: node tools/cargo-fmt-batch.mjs [--check]");
  process.exit(2);
}

const metadata = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version", "1", "--no-deps"], {
    encoding: "utf8",
    maxBuffer: 32 * 1024 * 1024,
  }),
);
const root = path.resolve(metadata.workspace_root);
const groups = new Map();

for (const pkg of metadata.packages) {
  for (const target of pkg.targets) {
    if (!target.src_path.endsWith(".rs")) {
      continue;
    }
    const relative = path.relative(root, target.src_path);
    const key = pkg.edition;
    if (!groups.has(key)) {
      groups.set(key, new Set());
    }
    groups.get(key).add(relative);
  }
}

// Stay well below the Windows command-line limit even after quoting and
// the fixed rustfmt arguments are included.
const MAX_BATCH_CHARS = 16_000;
let failed = false;
for (const [edition, filesSet] of groups) {
  const files = [...filesSet].sort();
  let batch = [];
  let batchChars = 0;
  const flush = () => {
    if (batch.length === 0) {
      return;
    }
    const args = ["--edition", edition];
    if (check) {
      args.push("--check");
    }
    args.push(...batch);
    const result = spawnSync("rustfmt", args, { cwd: root, stdio: "inherit" });
    if (result.error) {
      console.error(`rustfmt failed to start: ${result.error.message}`);
      process.exit(1);
    }
    if (result.status !== 0) {
      failed = true;
    }
    batch = [];
    batchChars = 0;
  };
  for (const file of files) {
    const cost = file.length + 3;
    if (batch.length > 0 && batchChars + cost > MAX_BATCH_CHARS) {
      flush();
    }
    batch.push(file);
    batchChars += cost;
  }
  flush();
}

process.exit(failed ? 1 : 0);
