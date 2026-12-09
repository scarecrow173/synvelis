import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  cargoCanonicalPath,
  collectTargetInventory,
  readCargoMetadata,
} from "./cargo-fmt-batched.mjs";

function parseRustDebugString(token) {
  if (!token.startsWith('"') || !token.endsWith('"')) {
    return token;
  }
  const jsonCompatible = token.replace(/\\u\{([0-9a-fA-F]+)\}/g, (_match, hex) =>
    String.fromCodePoint(Number.parseInt(hex, 16)),
  );
  try {
    return JSON.parse(jsonCompatible);
  } catch {
    return token.slice(1, -1);
  }
}

export function parseCargoFmtVerboseTargets(output) {
  const targets = [];
  for (const line of output.split(/\r?\n/)) {
    const match = line.match(/^\[([^ ]+) \(([^)]+)\)\] (.+)$/);
    if (!match) {
      continue;
    }
    targets.push({
      kind: match[1],
      edition: match[2],
      path: parseRustDebugString(match[3]),
    });
  }
  return targets;
}

function comparableTarget(target) {
  return {
    kind: target.kind,
    edition: String(target.edition),
    path: cargoCanonicalPath(target.path),
  };
}

function pathCounts(targets) {
  const counts = new Map();
  for (const target of targets) {
    counts.set(target.path, (counts.get(target.path) ?? 0) + 1);
  }
  return counts;
}

function missingPaths(sourceCounts, comparisonCounts) {
  const missing = [];
  for (const [targetPath, count] of sourceCounts) {
    const comparisonCount = comparisonCounts.get(targetPath) ?? 0;
    for (let index = comparisonCount; index < count; index += 1) {
      missing.push(targetPath);
    }
  }
  return missing;
}

function firstSequenceMismatch(cargoTargets, wrapperTargets) {
  const sharedLength = Math.min(cargoTargets.length, wrapperTargets.length);
  for (let index = 0; index < sharedLength; index += 1) {
    if (
      cargoTargets[index].path !== wrapperTargets[index].path ||
      cargoTargets[index].edition !== wrapperTargets[index].edition ||
      cargoTargets[index].kind !== wrapperTargets[index].kind
    ) {
      return {
        index,
        cargo: cargoTargets[index],
        wrapper: wrapperTargets[index],
      };
    }
  }
  if (cargoTargets.length !== wrapperTargets.length) {
    return {
      index: sharedLength,
      cargo: cargoTargets[sharedLength] ?? null,
      wrapper: wrapperTargets[sharedLength] ?? null,
    };
  }
  return null;
}

function pathsForEdition(targets, edition) {
  return targets.filter((target) => target.edition === edition).map((target) => target.path);
}

function arraysEqual(left, right) {
  return left.length === right.length && left.every((value, index) => value === right[index]);
}

export function compareTargetIdentity(cargoTargets, wrapperTargets, duplicateTargets = []) {
  const cargo = cargoTargets.map(comparableTarget);
  const wrapper = wrapperTargets.map(comparableTarget);
  const cargoCounts = pathCounts(cargo);
  const wrapperCounts = pathCounts(wrapper);
  const missing = missingPaths(cargoCounts, wrapperCounts);
  const extra = missingPaths(wrapperCounts, cargoCounts);
  const wrapperByPath = new Map(wrapper.map((target) => [target.path, target]));
  const editionMismatches = [];
  const kindMismatches = [];

  for (const cargoTarget of cargo) {
    const wrapperTarget = wrapperByPath.get(cargoTarget.path);
    if (!wrapperTarget) {
      continue;
    }
    if (cargoTarget.edition !== wrapperTarget.edition) {
      editionMismatches.push({
        path: cargoTarget.path,
        cargo: cargoTarget.edition,
        wrapper: wrapperTarget.edition,
      });
    }
    if (cargoTarget.kind !== wrapperTarget.kind) {
      kindMismatches.push({
        path: cargoTarget.path,
        cargo: cargoTarget.kind,
        wrapper: wrapperTarget.kind,
      });
    }
  }

  const sequenceMismatch = firstSequenceMismatch(cargo, wrapper);
  const editions = [...new Set([...cargo, ...wrapper].map((target) => target.edition))].sort();
  const withinEditionOrderMismatches = editions
    .map((edition) => ({
      edition,
      cargo: pathsForEdition(cargo, edition),
      wrapper: pathsForEdition(wrapper, edition),
    }))
    .filter((entry) => !arraysEqual(entry.cargo, entry.wrapper));

  return {
    cargoTargetLines: cargo.length,
    cargoUnique: new Set(cargo.map((target) => target.path)).size,
    wrapperTargets: wrapper.length,
    missingInWrapper: missing.length,
    extraInWrapper: extra.length,
    missingPaths: missing,
    extraPaths: extra,
    pathSequenceMatches: arraysEqual(
      cargo.map((target) => target.path),
      wrapper.map((target) => target.path),
    ),
    editionSequenceMatches: arraysEqual(
      cargo.map((target) => target.edition),
      wrapper.map((target) => target.edition),
    ),
    targetSequenceMatches: sequenceMismatch === null,
    firstSequenceMismatch: sequenceMismatch,
    editionParityMatches: editionMismatches.length === 0,
    editionMismatches,
    kindParityMatches: kindMismatches.length === 0,
    kindMismatches,
    withinEditionOrderMatches: withinEditionOrderMismatches.length === 0,
    withinEditionOrderMismatches,
    duplicateTargetPolicy:
      "cargo-fmt inserts targets into a BTreeSet keyed by canonical path; the first inserted target is kept and later duplicates do not replace its edition or kind",
    metadataDuplicateTargetCollapseCount: duplicateTargets.length,
    metadataDuplicateTargetCollapses: duplicateTargets,
  };
}

export function runCargoFmtVerboseCheck(cargoBin = process.env.CARGO || "cargo") {
  const result = spawnSync(cargoBin, ["fmt", "--all", "-v", "--", "--check"], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  if (result.error) {
    throw result.error;
  }
  return result;
}

export function buildTargetIdentityEvidence() {
  const cargoResult = runCargoFmtVerboseCheck();
  const cargoTargets = parseCargoFmtVerboseTargets(cargoResult.stdout);
  if (cargoTargets.length === 0) {
    throw new Error("cargo fmt verbose output did not contain target lines");
  }
  const inventory = collectTargetInventory((manifestPath) => readCargoMetadata(manifestPath));
  return {
    cargoFmtExitCode: cargoResult.status,
    ...compareTargetIdentity(cargoTargets, inventory.targets, inventory.duplicateTargets),
  };
}

export function writeTargetIdentityEvidence(outputPath) {
  const evidence = buildTargetIdentityEvidence();
  mkdirSync(path.dirname(outputPath), { recursive: true });
  writeFileSync(outputPath, `${JSON.stringify(evidence, null, 2)}\n`);
  return evidence;
}

export function main(argv = process.argv.slice(2)) {
  const outputPath = argv[0] ? path.resolve(argv[0]) : null;
  const evidence = outputPath ? writeTargetIdentityEvidence(outputPath) : buildTargetIdentityEvidence();
  process.stderr.write(
    `cargo-fmt-target-identity: cargo ${evidence.cargoTargetLines}, wrapper ${evidence.wrapperTargets}, ` +
      `missing ${evidence.missingInWrapper}, extra ${evidence.extraInWrapper}, ` +
      `target sequence ${evidence.targetSequenceMatches ? "match" : "mismatch"}, ` +
      `edition parity ${evidence.editionParityMatches ? "match" : "mismatch"}, ` +
      `within-edition order ${evidence.withinEditionOrderMatches ? "match" : "mismatch"}\n`,
  );
  return evidence.missingInWrapper === 0 &&
    evidence.extraInWrapper === 0 &&
    evidence.targetSequenceMatches &&
    evidence.editionParityMatches &&
    evidence.withinEditionOrderMatches
    ? 0
    : 1;
}

const invokedPath = process.argv[1] ? path.resolve(process.argv[1]) : "";
if (invokedPath === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main();
  } catch (error) {
    process.stderr.write(`cargo-fmt-target-identity: ${error.message}\n`);
    process.exitCode = 1;
  }
}
