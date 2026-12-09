import { spawnSync } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const FILE_ARGS_LEN_MAX = 24_000;

export function cargoCanonicalPath(filePath, platform = process.platform) {
  const pathModule = platform === "win32" ? path.win32 : path.posix;
  const normalized = pathModule.normalize(filePath);
  if (platform !== "win32") {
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

function encodeWtf8(value) {
  const bytes = [];
  for (let index = 0; index < value.length; index += 1) {
    let codePoint = value.charCodeAt(index);
    if (
      codePoint >= 0xd800 &&
      codePoint <= 0xdbff &&
      index + 1 < value.length &&
      value.charCodeAt(index + 1) >= 0xdc00 &&
      value.charCodeAt(index + 1) <= 0xdfff
    ) {
      codePoint =
        0x10000 + ((codePoint - 0xd800) << 10) + (value.charCodeAt(index + 1) - 0xdc00);
      index += 1;
    }

    if (codePoint < 0x80) {
      bytes.push(codePoint);
    } else if (codePoint < 0x800) {
      bytes.push(0xc0 | (codePoint >> 6), 0x80 | (codePoint & 0x3f));
    } else if (codePoint < 0x10000) {
      bytes.push(
        0xe0 | (codePoint >> 12),
        0x80 | ((codePoint >> 6) & 0x3f),
        0x80 | (codePoint & 0x3f),
      );
    } else {
      bytes.push(
        0xf0 | (codePoint >> 18),
        0x80 | ((codePoint >> 12) & 0x3f),
        0x80 | ((codePoint >> 6) & 0x3f),
        0x80 | (codePoint & 0x3f),
      );
    }
  }
  return bytes;
}

function compareNumbers(left, right) {
  if (left === right) {
    return 0;
  }
  return left < right ? -1 : 1;
}

function compareBytes(left, right) {
  const sharedLength = Math.min(left.length, right.length);
  for (let index = 0; index < sharedLength; index += 1) {
    const result = compareNumbers(left[index], right[index]);
    if (result !== 0) {
      return result;
    }
  }
  return compareNumbers(left.length, right.length);
}

function compareOsStrings(left, right) {
  return compareBytes(encodeWtf8(left), encodeWtf8(right));
}

function isSeparator(value, verbatim) {
  return value === "\\" || (!verbatim && value === "/");
}

function findSeparator(filePath, start, verbatim) {
  for (let index = start; index < filePath.length; index += 1) {
    if (isSeparator(filePath[index], verbatim)) {
      return index;
    }
  }
  return -1;
}

function parseNextPrefixComponent(filePath, start, verbatim) {
  const separator = findSeparator(filePath, start, verbatim);
  const end = separator === -1 ? filePath.length : separator;
  return {
    value: filePath.slice(start, end),
    end,
    next: separator === -1 ? end : end + 1,
  };
}

function asciiUppercaseByte(value) {
  const code = value.charCodeAt(0);
  return code >= 97 && code <= 122 ? code - 32 : code;
}

function parseWindowsPrefix(filePath) {
  const normalizedHead = filePath.slice(0, 8).replaceAll("/", "\\");
  if (!normalizedHead.startsWith("\\\\")) {
    if (/^[A-Za-z]:/.test(filePath)) {
      return { kind: "disk", drive: asciiUppercaseByte(filePath), end: 2, verbatim: false };
    }
    return null;
  }

  if (filePath.startsWith("\\\\?\\")) {
    if (normalizedHead.startsWith("\\\\?\\UNC\\")) {
      const server = parseNextPrefixComponent(filePath, 8, true);
      const share = parseNextPrefixComponent(filePath, server.next, true);
      return {
        kind: "verbatimUnc",
        server: server.value,
        share: share.value,
        end: share.value.length > 0 ? share.end : server.end,
        verbatim: true,
      };
    }

    const rest = filePath.slice(4);
    if (
      /^[A-Za-z]:/.test(rest) &&
      (rest.length === 2 || rest[2] === "\\" || rest[2] === "/")
    ) {
      return {
        kind: "verbatimDisk",
        drive: asciiUppercaseByte(rest),
        end: 6,
        verbatim: true,
      };
    }

    const component = parseNextPrefixComponent(filePath, 4, true);
    return { kind: "verbatim", value: component.value, end: component.end, verbatim: true };
  }

  if (normalizedHead.startsWith("\\\\.\\")) {
    const component = parseNextPrefixComponent(filePath, 4, false);
    return { kind: "deviceNs", value: component.value, end: component.end, verbatim: false };
  }

  const server = parseNextPrefixComponent(filePath, 2, false);
  const share = parseNextPrefixComponent(filePath, server.next, false);
  if (server.value.length > 0 && share.value.length > 0) {
    return {
      kind: "unc",
      server: server.value,
      share: share.value,
      end: share.end,
      verbatim: false,
    };
  }
  return null;
}

function includeCurDir(filePath, start, verbatim) {
  if (filePath[start] !== ".") {
    return false;
  }
  return start + 1 === filePath.length || isSeparator(filePath[start + 1], verbatim);
}

function pushBodyComponents(filePath, start, verbatim, components) {
  let index = start;
  while (index < filePath.length) {
    const separator = findSeparator(filePath, index, verbatim);
    const end = separator === -1 ? filePath.length : separator;
    const component = filePath.slice(index, end);
    if (component === "..") {
      components.push({ type: "parent" });
    } else if (component === ".") {
      if (verbatim) {
        components.push({ type: "cur" });
      }
    } else if (component.length > 0) {
      components.push({ type: "normal", value: component });
    }
    index = separator === -1 ? filePath.length : end + 1;
  }
}

function windowsPathComponents(filePath) {
  const prefix = parseWindowsPrefix(filePath);
  const components = [];
  let index = 0;
  let verbatim = false;
  let hasRoot = false;

  if (prefix) {
    components.push({ type: "prefix", prefix });
    index = prefix.end;
    verbatim = prefix.verbatim;
  }

  if (index < filePath.length && (filePath[index] === "\\" || filePath[index] === "/")) {
    components.push({ type: "root" });
    index += 1;
    hasRoot = true;
  } else if (prefix && prefix.kind !== "disk" && !prefix.verbatim) {
    components.push({ type: "root" });
    hasRoot = true;
  }

  if (!prefix && !hasRoot && includeCurDir(filePath, index, verbatim)) {
    components.push({ type: "cur" });
    index += 1;
  }

  pushBodyComponents(filePath, index, verbatim, components);
  return components;
}

function posixPathComponents(filePath) {
  const components = [];
  let index = 0;
  let hasRoot = false;
  if (filePath.startsWith("/")) {
    components.push({ type: "root" });
    index = 1;
    hasRoot = true;
  }
  if (
    !hasRoot &&
    filePath[index] === "." &&
    (index + 1 === filePath.length || filePath[index + 1] === "/")
  ) {
    components.push({ type: "cur" });
    index += 1;
  }

  while (index < filePath.length) {
    const separator = filePath.indexOf("/", index);
    const end = separator === -1 ? filePath.length : separator;
    const component = filePath.slice(index, end);
    if (component === "..") {
      components.push({ type: "parent" });
    } else if (component !== "." && component.length > 0) {
      components.push({ type: "normal", value: component });
    }
    index = separator === -1 ? filePath.length : end + 1;
  }
  return components;
}

const PREFIX_KIND_ORDER = {
  verbatim: 0,
  verbatimUnc: 1,
  verbatimDisk: 2,
  deviceNs: 3,
  unc: 4,
  disk: 5,
};

const COMPONENT_TYPE_ORDER = {
  prefix: 0,
  root: 1,
  cur: 2,
  parent: 3,
  normal: 4,
};

function comparePrefixes(left, right) {
  const kindResult = compareNumbers(
    PREFIX_KIND_ORDER[left.kind],
    PREFIX_KIND_ORDER[right.kind],
  );
  if (kindResult !== 0) {
    return kindResult;
  }

  switch (left.kind) {
    case "verbatim":
    case "deviceNs":
      return compareOsStrings(left.value, right.value);
    case "verbatimUnc":
    case "unc": {
      const serverResult = compareOsStrings(left.server, right.server);
      return serverResult === 0 ? compareOsStrings(left.share, right.share) : serverResult;
    }
    case "verbatimDisk":
    case "disk":
      return compareNumbers(left.drive, right.drive);
    default:
      return 0;
  }
}

function compareComponents(left, right) {
  const typeResult = compareNumbers(
    COMPONENT_TYPE_ORDER[left.type],
    COMPONENT_TYPE_ORDER[right.type],
  );
  if (typeResult !== 0) {
    return typeResult;
  }
  if (left.type === "prefix") {
    return comparePrefixes(left.prefix, right.prefix);
  }
  if (left.type === "normal") {
    return compareOsStrings(left.value, right.value);
  }
  return 0;
}

function compareComponentSequences(leftComponents, rightComponents) {
  const sharedLength = Math.min(leftComponents.length, rightComponents.length);
  for (let index = 0; index < sharedLength; index += 1) {
    const result = compareComponents(leftComponents[index], rightComponents[index]);
    if (result !== 0) {
      return result;
    }
  }
  return compareNumbers(leftComponents.length, rightComponents.length);
}

export function compareWindowsTargetPaths(left, right) {
  return compareComponentSequences(windowsPathComponents(left), windowsPathComponents(right));
}

export function comparePosixTargetPaths(left, right) {
  return compareComponentSequences(posixPathComponents(left), posixPathComponents(right));
}

function compareTargetPathsForPlatform(left, right, platform) {
  return platform === "win32"
    ? compareWindowsTargetPaths(left, right)
    : comparePosixTargetPaths(left, right);
}

export function compareTargetPaths(left, right) {
  return compareTargetPathsForPlatform(left, right, process.platform);
}

function hexEncoded(value) {
  return encodeWtf8(value)
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
}

function prefixIdentityKey(prefix) {
  switch (prefix.kind) {
    case "verbatim":
    case "deviceNs":
      return `${prefix.kind}:${hexEncoded(prefix.value)}`;
    case "verbatimUnc":
    case "unc":
      return `${prefix.kind}:${hexEncoded(prefix.server)}:${hexEncoded(prefix.share)}`;
    default:
      return `${prefix.kind}:${prefix.drive}`;
  }
}

function componentIdentityKey(component) {
  if (component.type === "prefix") {
    return `prefix:${prefixIdentityKey(component.prefix)}`;
  }
  if (component.type === "normal") {
    return `normal:${hexEncoded(component.value)}`;
  }
  return component.type;
}

function pathIdentityKey(filePath, platform = process.platform) {
  const components =
    platform === "win32" ? windowsPathComponents(filePath) : posixPathComponents(filePath);
  return components.map(componentIdentityKey).join("\0");
}

function canonicalize(filePath, platform = process.platform) {
  const pathModule = platform === "win32" ? path.win32 : path.posix;
  try {
    return cargoCanonicalPath(realpathSync.native(filePath), platform);
  } catch {
    return cargoCanonicalPath(pathModule.resolve(filePath), platform);
  }
}

function targetFromMetadata(target, canonicalizePath) {
  return {
    path: canonicalizePath(target.src_path),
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
  options = {},
) {
  const platform = options.platform ?? process.platform;
  const pathModule = platform === "win32" ? path.win32 : path.posix;
  const canonicalizePath =
    options.canonicalizePath ?? ((filePath) => canonicalize(filePath, platform));
  const pathExists = options.pathExists ?? existsSync;
  const canonicalPathIdentityKey = (filePath) =>
    pathIdentityKey(cargoCanonicalPath(filePath, platform), platform);
  const metadataManifestKeys = new Set(
    (metadata.packages ?? []).map((pkg) => canonicalPathIdentityKey(pkg.manifest_path)),
  );

  for (const pkg of metadata.packages ?? []) {
    for (const metadataTarget of pkg.targets ?? []) {
      const target = targetFromMetadata(metadataTarget, canonicalizePath);
      const key = canonicalPathIdentityKey(target.path);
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
      const manifestPath = pathModule.join(dependency.path, "Cargo.toml");
      if (!pathExists(manifestPath) || metadataManifestKeys.has(canonicalPathIdentityKey(manifestPath))) {
        continue;
      }
      visitedDependencyNames.add(dependency.name);
      addTargetsFromMetadata(
        readMetadata(manifestPath),
        targets,
        visitedDependencyNames,
        readMetadata,
        duplicateTargets,
        options,
      );
    }
  }

  return targets;
}

export function collectTargetInventory(readMetadata, options = {}) {
  const platform = options.platform ?? process.platform;
  const insertionOrderTargets = new Map();
  const duplicateTargets = [];
  addTargetsFromMetadata(
    readMetadata(null),
    insertionOrderTargets,
    new Set(),
    readMetadata,
    duplicateTargets,
    options,
  );
  return {
    targets: [...insertionOrderTargets.values()].sort((left, right) =>
      compareTargetPathsForPlatform(left.path, right.path, platform),
    ),
    duplicateTargets,
  };
}

export function collectTargets(readMetadata, options = {}) {
  return collectTargetInventory(readMetadata, options).targets;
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
