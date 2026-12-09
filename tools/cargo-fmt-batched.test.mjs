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
  cargoCanonicalPath,
  collectTargetInventory,
  collectTargets,
  compareTargetPaths,
  planRustfmtBatches,
} from "./cargo-fmt-batched.mjs";
import {
  compareTargetIdentity,
  parseCargoFmtVerboseTargets,
} from "./cargo-fmt-target-identity.mjs";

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

function canonical(filePath) {
  return cargoCanonicalPath(realpathSync.native(filePath));
}

describe("target collection", () => {
  it("collects recursive path dependency targets once in cargo-fmt canonical path order", () => {
    const root = tempDir();
    try {
      const workspaceCrate = path.join(root, "crates", "app");
      const externalCrate = path.join(root, "aaa-helper");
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
              target(workspaceCrate, path.join("src", "lib.rs"), "2021", ["test"]),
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

      const inventory = collectTargetInventory(readMetadata);
      assert.deepEqual(requestedManifests, [null, externalManifest]);
      assert.deepEqual(
        inventory.targets.map((entry) => entry.path),
        [externalLib, lib, integration].map((file) => canonical(file)),
      );
      assert.equal(inventory.targets.length, 3);
      assert.deepEqual(
        inventory.targets.find((entry) => entry.path === canonical(lib)),
        { path: canonical(lib), edition: "2024", kind: "lib" },
      );
      assert.deepEqual(inventory.duplicateTargets, [
        {
          path: canonical(lib),
          kept: { edition: "2024", kind: "lib" },
          skipped: { edition: "2021", kind: "test" },
        },
      ]);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  it("orders paths component-wise instead of using raw string ordering", () => {
    const root = tempDir();
    try {
      const child = path.join(root, "foo", "bar.rs");
      const dottedSibling = path.join(root, "foo.txt");
      assert.ok(compareTargetPaths(child, dottedSibling) < 0);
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

  it("stable-partitions a mixed-edition fixture while preserving canonical order inside editions", () => {
    const root = tempDir();
    try {
      const aa = writeRustFile(root, "aa.rs");
      const bb = writeRustFile(root, "bb.rs");
      const cc = writeRustFile(root, "cc.rs");
      const dd = writeRustFile(root, "dd.rs");
      const metadata = {
        packages: [
          {
            name: "mixed",
            manifest_path: path.join(root, "Cargo.toml"),
            targets: [
              target(root, "cc.rs", "2024"),
              target(root, "aa.rs", "2024"),
              target(root, "dd.rs", "2021"),
              target(root, "bb.rs", "2021"),
            ],
            dependencies: [],
          },
        ],
      };

      const targets = collectTargets(() => metadata);
      assert.deepEqual(
        targets.map((entry) => entry.path),
        [aa, bb, cc, dd].map((file) => canonical(file)),
      );

      const batches = planRustfmtBatches(targets);
      assert.deepEqual(
        batches.map((batch) => [batch.edition, batch.files]),
        [
          ["2021", [bb, dd].map((file) => canonical(file))],
          ["2024", [aa, cc].map((file) => canonical(file))],
        ],
      );
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("target identity evidence", () => {
  it("parses cargo-fmt verbose target lines with Rust debug path escaping", () => {
    const verbose = String.raw`[bin (2024)] "\\\\?\\G:\\fixture\\src.rs"
`;
    assert.deepEqual(parseCargoFmtVerboseTargets(verbose), [
      {
        kind: "bin",
        edition: "2024",
        path: "\\\\?\\G:\\fixture\\src.rs",
      },
    ]);
  });

  it("reports sequence, edition parity, and within-edition order separately", () => {
    const root = tempDir();
    try {
      const aa = cargoCanonicalPath(path.join(root, "aa.rs"));
      const bb = cargoCanonicalPath(path.join(root, "bb.rs"));
      const cc = cargoCanonicalPath(path.join(root, "cc.rs"));
      const cargoTargets = [
        { kind: "lib", edition: "2024", path: aa },
        { kind: "test", edition: "2021", path: bb },
        { kind: "test", edition: "2024", path: cc },
      ];

      const matching = compareTargetIdentity(cargoTargets, cargoTargets);
      assert.equal(matching.missingInWrapper, 0);
      assert.equal(matching.extraInWrapper, 0);
      assert.equal(matching.targetSequenceMatches, true);
      assert.equal(matching.editionParityMatches, true);
      assert.equal(matching.withinEditionOrderMatches, true);

      const reordered = compareTargetIdentity(cargoTargets, [
        cargoTargets[2],
        cargoTargets[0],
        cargoTargets[1],
      ]);
      assert.equal(reordered.missingInWrapper, 0);
      assert.equal(reordered.extraInWrapper, 0);
      assert.equal(reordered.targetSequenceMatches, false);
      assert.equal(reordered.editionParityMatches, true);
      assert.equal(reordered.withinEditionOrderMatches, false);

      const wrongEdition = compareTargetIdentity(cargoTargets, [
        { ...cargoTargets[0], edition: "2021" },
        cargoTargets[1],
        cargoTargets[2],
      ]);
      assert.equal(wrongEdition.editionParityMatches, false);
      assert.equal(wrongEdition.editionMismatches.length, 1);
    } finally {
      rmSync(root, { recursive: true, force: true });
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
