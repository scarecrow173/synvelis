import { spawnSync } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const FILE_ARGS_LEN_MAX = 24_000;

export function cargoCanonicalPath(filePath) {
  const normalized = path.normalize(filePath);
  if (process.platform !== "win32") {
    return normalized;
  }

  const windowsPath = normalized.replaceAll("/", "\\");
  if (windowsPath.startsWith("\\\\?\\")) {
    return windowsPath;
  }
  if (/^[A-Za-z]:\\/.test(windowsPath)) {
    return `\\\\?\\${windowsPath}`;
  }
  if (windowsPath.startsWith("\\\\")) {
    return `\\\\?\\UNC\\${windowsPath.slice(2)}`;
  }
  return windowsPath;
}

function pathComponents(filePath) {
  const canonicalPath = cargoCanonicalPath(filePath);
  if (process.platform !== "win32") {
    const root = canonicalPath.startsWith("/") ? ["/"] : [];
    const rest = canonicalPath.replace(/^\/+/, "");
    return [...root, ...rest.split("/").filter(Boolean)];
  }

  let prefix = "";
  let rest = canonicalPath;
  if (canonicalPath.startsWith("\\\\?\\UNC\\")) {
    const uncParts = canonicalPath.slice("\\\\?\\UNC\\".length).split("\\");
    prefix = `\\\\?\\UNC\\${uncParts[0]}\\${uncParts[1] ?? ""}`;
    rest = uncParts.slice(2).join("\\");
  } else if (canonicalPath.startsWith("\\\\?\\")) {
    prefix = canonicalPath.slice(0, "\\\\?\\C:".length);
    rest = canonicalPath.slice(prefix.length);
  } else if (/^[A-Za-z]:/.test(canonicalPath)) {
    prefix = canonicalPath.slice(0, 2);
    rest = canonicalPath.slice(2);
  }

  rest = rest.replace(/^\\+/, "");
  return [prefix, "\\", ...rest.split("\\").filter(Boolean)];
}

function compareValues(left, right) {
  if (left === right) {
    return 0;
  }
  return left < right ? -1 : 1;
}

export function compareTargetPaths(left, right) {
  const leftComponents = pathComponents(left);
  const rightComponents = pathComponents(right);
  const sharedLength = Math.min(leftComponents.length, rightComponents.length);
  for (let index = 0; index < sharedLength; index += 1) {
    const result = compareValues(leftComponents[index], rightComponents[index]);
    if (result !== 0) {
      return result;
    }
  }
  return compareValues(leftComponents.length, rightComponents.length);
}

function pathIdentityKey(filePath) {
  return pathComponents(filePath).join("\0");
}

function canonicalize(filePath) {
  try {
    return cargoCanonicalPath(realpathSync.native(filePath));
  } catch {
    return cargoCanonicalPath(path.resolve(filePath));
  }
}

function targetFromMetadata(target) {
  return {
    path: canonicalize(target.src_path),
    edition: String(target.edition),
    kind: String(target.kind?.[0] ?? ""),
  };
}

export function addTargetsFromMetadata(
  metadata,
  targets,
  visitedDependencyNames,
  readMetadata,
  duplicateTargets = [],
) {
  const metadataManifestKeys = new Set(
    (metadata.packages ?? []).map((pkg) => pathIdentityKey(pkg.manifest_path)),
  );

  for (const pkg of metadata.packages ?? []) {
    for (const metadataTarget of pkg.targets ?? []) {
      const target = targetFromMetadata(metadataTarget);
      const key = pathIdentityKey(target.path);
      const kept = targets.get(key);
      if (kept) {
        duplicateTargets.push({
          path: target.path,
          kept: { edition: kept.edition, kind: kept.kind },
          skipped: { edition: target.edition, kind: target.kind },
        });
      } else {
        targets.set(key, target);
      }
    }

    for (const dependency of pkg.dependencies ?? []) {
      if (!dependency.path || visitedDependencyNames.has(dependency.name)) {
        continue;
      }
      const manifestPath = path.join(dependency.path, "Cargo.toml");
      if (!existsSync(manifestPath) || metadataManifestKeys.has(pathIdentityKey(manifestPath))) {
        continue;
      }
      visitedDependencyNames.add(dependency.name);
      addTargetsFromMetadata(
        readMetadata(manifestPath),
        targets,
        visitedDependencyNames,
        readMetadata,
        duplicateTargets,
      );
    }
  }

  return targets;
}

export function collectTargetInventory(readMetadata) {
  const insertionOrderTargets = new Map();
  const duplicateTargets = [];
  addTargetsFromMetadata(
    readMetadata(null),
    insertionOrderTargets,
    new Set(),
    readMetadata,
    duplicateTargets,
  );
  return {
    targets: [...insertionOrderTargets.values()].sort((left, right) =>
      compareTargetPaths(left.path, right.path),
    ),
    duplicateTargets,
  };
}

export function collectTargets(readMetadata) {
  return collectTargetInventory(readMetadata).targets;
}

export function planRustfmtBatches(targets, maxFileArgsChars = FILE_ARGS_LEN_MAX) {
  const byEdition = new Map();
  for (const target of targets) {
    if (!byEdition.has(target.edition)) {
      byEdition.set(target.edition, []);
    }
    byEdition.get(target.edition).push(target.path);
  }

  const batches = [];
  for (const edition of [...byEdition.keys()].sort()) {
    let files = [];
    let fileArgsChars = 0;
    const flush = () => {
      if (files.length > 0) {
        batches.push({ edition, files, fileArgsChars });
        files = [];
        fileArgsChars = 0;
      }
    };

    for (const file of byEdition.get(edition)) {
      const cost = file.length + 1;
      if (files.length > 0 && fileArgsChars + cost > maxFileArgsChars) {
        flush();
      }
      files.push(file);
      fileArgsChars += cost;
    }
    flush();
  }
  return batches;
}

export function readCargoMetadata(manifestPath, cargoBin = process.env.CARGO || "cargo") {
  const args = ["metadata", "--format-version", "1", "--no-deps"];
  if (manifestPath) {
    args.push("--manifest-path", manifestPath);
  }

  let result = spawnSync(cargoBin, [...args, "--offline"], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  if (result.error || result.status !== 0) {
    result = spawnSync(cargoBin, args, {
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
    });
  }
  if (result.error) {
    throw result.error;
  }
  if (result.status !== 0) {
    throw new Error(`cargo metadata failed with exit code ${result.status}\n${result.stderr}`);
  }
  return JSON.parse(result.stdout);
}

export function parseArgs(argv) {
  const rustfmtArgs = [];
  let verbose = false;
  let passThrough = false;

  for (const arg of argv) {
    if (!passThrough && arg === "--") {
      passThrough = true;
    } else if (!passThrough && (arg === "--verbose" || arg === "-v")) {
      verbose = true;
    } else {
      rustfmtArgs.push(arg);
    }
  }

  return { rustfmtArgs, verbose };
}

export function runRustfmtBatches(
  batches,
  rustfmtArgs,
  { rustfmtBin = process.env.RUSTFMT || "rustfmt", verbose = false } = {},
) {
  let firstFailure = 0;
  for (const [index, batch] of batches.entries()) {
    if (verbose) {
      process.stderr.write(
        `cargo-fmt-batched: batch ${index + 1}/${batches.length}: ` +
          `${batch.files.length} target roots, ${batch.fileArgsChars} file-arg chars, edition ${batch.edition}\n`,
      );
    }
    const result = spawnSync(
      rustfmtBin,
      [...batch.files, "--edition", batch.edition, ...rustfmtArgs],
      { stdio: "inherit" },
    );
    if (result.error) {
      process.stderr.write(`cargo-fmt-batched: could not run rustfmt: ${result.error.message}\n`);
      return 1;
    }
    if (result.status !== 0 && firstFailure === 0) {
      firstFailure = result.status ?? 1;
    }
  }
  return firstFailure;
}

export function main(argv = process.argv.slice(2)) {
  const { rustfmtArgs, verbose } = parseArgs(argv);
  const readMetadata = (manifestPath) => readCargoMetadata(manifestPath);
  const targets = collectTargets(readMetadata);
  if (targets.length === 0) {
    process.stderr.write("cargo-fmt-batched: failed to find targets\n");
    return 1;
  }

  const batches = planRustfmtBatches(targets);
  const editions = new Set(targets.map((target) => target.edition));
  process.stderr.write(
    `cargo-fmt-batched: ${targets.length} target roots, ${editions.size} editions, ` +
      `${batches.length} rustfmt batches\n`,
  );
  return runRustfmtBatches(batches, rustfmtArgs, { verbose });
}

const invokedPath = process.argv[1] ? path.resolve(process.argv[1]) : "";
if (invokedPath === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main();
  } catch (error) {
    process.stderr.write(`cargo-fmt-batched: ${error.message}\n`);
    process.exitCode = 1;
  }
}
