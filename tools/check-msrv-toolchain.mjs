import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const version = /^([0-9]+)\.([0-9]+)(?:\.([0-9]+))?$/;

export function assertMinimumToolchain(manifest, rustcVersion) {
  // A narrow parser for the version declaration used by this workspace.
  // Fail on absent/ambiguous declarations rather than defaulting to the host Rust.
  const lines = manifest.replaceAll("\r\n", "\n").split("\n");
  let workspacePackage = false;
  let sections = 0;
  const declarations = [];
  for (const line of lines) {
    if (/^\s*\[/.test(line)) {
      workspacePackage = /^\s*\[workspace\.package\]\s*(?:#.*)?$/.test(line);
      if (workspacePackage) sections++;
    } else if (workspacePackage && /^\s*rust-version\s*=/.test(line)) {
      declarations.push(line);
    }
  }
  const declared = declarations[0]?.match(/^\s*rust-version\s*=\s*(?:"([^"]+)"|'([^']+)')\s*(?:#.*)?$/);
  const minimum = (declared?.[1] ?? declared?.[2])?.match(version);
  if (sections !== 1 || declarations.length !== 1 || !minimum) {
    throw new Error("Expected exactly one literal [workspace.package].rust-version in Cargo.toml");
  }
  const actual = rustcVersion.trim().match(/^rustc ([0-9]+\.[0-9]+\.[0-9]+)(?:\s+\([^\r\n]+\))?$/)?.[1];
  const expected = [minimum[1], minimum[2], minimum[3] ?? "0"].join(".");
  if (!actual || actual !== expected) {
    throw new Error("Cargo.toml declares Rust " + expected + " but " + rustcVersion.trim() +
      " is active; keep a separate MSRV lane when the CI toolchains differ");
  }
  return actual;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const actual = assertMinimumToolchain(readFileSync(new URL("../Cargo.toml", import.meta.url), "utf8"),
      execFileSync("rustc", ["--version"], { encoding: "utf8" }));
    console.log("Running the declared minimum Rust toolchain: " + actual);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
