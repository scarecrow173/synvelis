import { spawnSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const cargoName = /^[A-Za-z0-9_][A-Za-z0-9_-]*$/;
const isRelativeFile = (file) => typeof file === "string" &&
  !/[\x00-\x1f\\]/.test(file) && file.split("/").every((part) => part !== "" && part !== "." && part !== "..");
const full = (reason, mode = "full") => ({ mode, reason, packages: [], needGpui: true, needAlsa: true });
const localDir = (p, root, file) => {
  if (typeof file !== "string" || !p.isAbsolute(file)) return null;
  const dir = p.relative(root, p.resolve(file)).split(p.sep).join("/");
  if (!dir || dir === ".." || dir.startsWith("../") || p.isAbsolute(dir)) return null;
  return p === path.win32 ? dir.toLowerCase() : dir;
};

/** metadata must come from cargo metadata --locked --no-deps on this checkout. */
export function resolvePrScope({ mode, changedFiles, metadata }) {
  if (mode === "mq-full") return full("merge-queue", mode);
  if (mode !== "adaptive") return full("workspace-change");
  if (!Array.isArray(changedFiles) || changedFiles.length === 0 || changedFiles.length > 2000 ||
      !changedFiles.every(isRelativeFile)) return full("unavailable-changes");

  const root = metadata?.workspace_root;
  const ids = metadata?.workspace_members;
  if (typeof root !== "string" || !Array.isArray(ids) || ids.length === 0 ||
      !Array.isArray(metadata?.packages)) return full("unavailable-metadata");
  const p = /^(?:[A-Za-z]:[\\/]|\\\\)/.test(root) ? path.win32 : path.posix;
  if (!p.isAbsolute(root)) return full("unavailable-metadata");

  const members = new Map();
  const directories = new Map();
  for (const pkg of metadata.packages.filter((pkg) => ids.includes(pkg?.id))) {
    const dir = typeof pkg.manifest_path === "string" && localDir(p, root, p.dirname(pkg.manifest_path));
    if (!dir || !cargoName.test(pkg.name ?? "") || !Array.isArray(pkg.dependencies) ||
        members.has(pkg.name) || directories.has(dir)) return full("ambiguous-workspace-member");
    members.set(pkg.name, { dir, deps: pkg.dependencies });
    directories.set(dir, pkg.name);
  }
  if (new Set(ids).size !== members.size || members.size !== ids.length) return full("missing-workspace-member");

  const reverse = new Map([...members.keys()].map((name) => [name, new Set()]));
  for (const [name, { deps }] of members) {
    for (const dep of deps) {
      // Path identity handles Cargo renames. Include dev/build/target and
      // optional edges to avoid silently omitting verification consumers.
      if (dep?.path == null) {
        if (dep?.source == null && members.has(dep?.name)) return full("workspace-edge-without-path");
        continue;
      }
      const dir = localDir(p, root, dep.path);
      const target = directories.get(dir);
      if (target) reverse.get(target).add(name);
      else if (members.has(dep.name)) return full("ambiguous-workspace-edge");
    }
  }

  const owners = [...directories].sort(([a], [b]) => b.length - a.length);
  const impacts = new Set();
  for (const raw of changedFiles) {
    const file = p === path.win32 ? raw.toLowerCase() : raw;
    const owner = owners.find(([dir]) => file.startsWith(dir + "/"))?.[1];
    if (!owner) return full("unowned-path");
    impacts.add(owner);
  }
  // Insertion during Set iteration adds transitive owners without recursion.
  for (const name of impacts) for (const user of reverse.get(name)) impacts.add(user);
  if (impacts.size >= Math.ceil(members.size * 0.6)) return full("workspace-majority");
  const packages = [...impacts].sort();
  const needGpui = impacts.has("synvelis-app");
  return { mode, reason: "reverse-workspace-dependencies", packages, needGpui,
    needAlsa: needGpui || impacts.has("synvelis-recording") };
}

if (process.argv[1] && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url) {
  let changedFiles;
  try { changedFiles = JSON.parse(process.env.CHANGED_FILES ?? "[]"); } catch { /* full below */ }
  const mode = process.env.PRECHECK_MODE;
  let metadata;
  if (mode === "adaptive") {
    const proc = spawnSync("cargo", ["metadata", "--no-deps", "--format-version", "1", "--locked"], {
      encoding: "utf8", maxBuffer: 16 * 1024 * 1024, timeout: 30000,
    });
    if (proc.status === 0) {
      try { metadata = JSON.parse(proc.stdout); } catch { /* full below */ }
    }
  }
  const scope = resolvePrScope({ mode, changedFiles, metadata });
  if (process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT,
      `mode=${scope.mode}\npackages=${JSON.stringify(scope.packages)}\nneed_gpui=${scope.needGpui}\nneed_alsa=${scope.needAlsa}\n`);
  }
  console.log(JSON.stringify(scope));
}
