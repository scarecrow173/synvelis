import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  collectTargets,
  planRustfmtBatches,
} from "./cargo-fmt-batched.mjs";

const scriptPath = fileURLToPath(new URL("./cargo-fmt-batched.mjs", import.meta.url));

function tempDir() {
  return mkdtempSync(path.join(tmpdir(), "cargo-fmt-batched-"));
}

function writeRustFile(root, relativePath, contents = "pub fn value() {}\n") {
  const filePath = path.join(root, relativePath);
  mkdirSync(path.dirname(filePath), { recursive: true });
  writeFileSync(filePath, contents);
  return filePath;
}

function target(root, relativePath, edition = "2024", kind = ["lib"]) {
  return {
    src_path: path.join(root, relativePath),
    edition,
    kind,
  };
}

describe("target collection", () => {
  it("collects workspace target roots and recursive local path dependency targets once", () => {
    const root = tempDir();
    try {
      const workspaceCrate = path.join(root, "crates", "app");
      const externalCrate = path.join(root, "external", "helper");
      const lib = writeRustFile(workspaceCrate, path.join("src", "lib.rs"));
      const integration = writeRustFile(workspaceCrate, path.join("tests", "integration.rs"));
      const externalLib = writeRustFile(externalCrate, path.join("src", "lib.rs"));
      const workspaceManifest = path.join(workspaceCrate, "Cargo.toml");
      const externalManifest = path.join(externalCrate, "Cargo.toml");
      writeFileSync(workspaceManifest, "");
      writeFileSync(externalManifest, "");

      const workspaceMetadata = {
        packages: [
          {
            name: "app",
            manifest_path: workspaceManifest,
            targets: [
              target(workspaceCrate, path.join("src", "lib.rs")),
              target(workspaceCrate, path.join("tests", "integration.rs"), "2024", ["test"]),
              target(workspaceCrate, path.join("src", "lib.rs"), "2024", ["test"]),
            ],
            dependencies: [{ name: "helper", path: externalCrate }],
          },
        ],
      };
      const externalMetadata = {
        packages: [
          {
            name: "helper",
            manifest_path: externalManifest,
            targets: [target(externalCrate, path.join("src", "lib.rs"))],
            dependencies: [],
          },
        ],
      };
      const requestedManifests = [];
      const readMetadata = (manifestPath) => {
        requestedManifests.push(manifestPath);
        return manifestPath === null ? workspaceMetadata : externalMetadata;
      };

      const targets = collectTargets(readMetadata);
      assert.deepEqual(requestedManifests, [null, externalManifest]);
      assert.deepEqual(
        targets.map((entry) => entry.path),
        [lib, integration, externalLib].map((file) => realpathSync.native(file)).sort(),
      );
      assert.equal(targets.length, 3);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("rustfmt batch planning", () => {
  it("splits file arguments at the configured boundary without dropping or reordering targets", () => {
    const targets = [
      { path: "a".repeat(18), edition: "2024" },
      { path: "b".repeat(18), edition: "2024" },
      { path: "c".repeat(18), edition: "2024" },
      { path: "d".repeat(10), edition: "2021" },
    ];

    const batches = planRustfmtBatches(targets, 40);
    const edition2024 = batches.filter((batch) => batch.edition === "2024");
    assert.equal(edition2024.length, 2);
    assert.deepEqual(
      batches.flatMap((batch) => batch.files),
      ["d".repeat(10), "a".repeat(18), "b".repeat(18), "c".repeat(18)],
    );
    for (const batch of batches) {
      assert.ok(batch.fileArgsChars <= 40, JSON.stringify(batch));
    }
  });
});

describe("CLI behavior", () => {
  it("passes a clean fixture, detects a violation, and rewrite mode makes it clean", () => {
    const root = tempDir();
    try {
      writeFileSync(
        path.join(root, "Cargo.toml"),
        '[workspace]\nresolver = "2"\nmembers = ["crate"]\n',
      );
      const crateRoot = path.join(root, "crate");
      mkdirSync(path.join(crateRoot, "src"), { recursive: true });
      writeFileSync(
        path.join(crateRoot, "Cargo.toml"),
        '[package]\nname = "fixture-crate"\nversion = "0.1.0"\nedition = "2024"\n',
      );
      const libPath = path.join(crateRoot, "src", "lib.rs");
      const clean = "pub fn formatted() {\n    let value = 1;\n    assert_eq!(value, 1);\n}\n";
      const dirty = "pub fn formatted(){let value=1;assert_eq!(value,1);}\n";
      writeFileSync(libPath, clean);

      const run = (args) =>
        spawnSync(process.execPath, [scriptPath, ...args], {
          cwd: root,
          encoding: "utf8",
        });

      const cleanCheck = run(["--check"]);
      assert.equal(cleanCheck.status, 0, cleanCheck.stderr + cleanCheck.stdout);

      writeFileSync(libPath, dirty);
      const dirtyCheck = run(["--check"]);
      assert.equal(dirtyCheck.status, 1, dirtyCheck.stderr + dirtyCheck.stdout);
      assert.match(dirtyCheck.stdout + dirtyCheck.stderr, /Diff in/);

      const rewrite = run([]);
      assert.equal(rewrite.status, 0, rewrite.stderr + rewrite.stdout);
      assert.notEqual(readFileSync(libPath, "utf8"), dirty);
      const rewrittenCheck = run(["--check"]);
      assert.equal(rewrittenCheck.status, 0, rewrittenCheck.stderr + rewrittenCheck.stdout);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
