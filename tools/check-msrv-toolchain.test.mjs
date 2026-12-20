import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { assertMinimumToolchain } from "./check-msrv-toolchain.mjs";

const source = readFileSync(new URL("../Cargo.toml", import.meta.url), "utf8");
const sample = '[workspace.package]\nrust-version = "1.100"\n';
const stable = "rustc 1.100.0 (0ef1bc386 2026-11-09)\n";

test("actual manifest and stable Rust share the full declared minimum version", () => {
  assert.equal(assertMinimumToolchain(source, stable), "1.100.0");
  assert.equal(assertMinimumToolchain(sample.replace("1.100", "1.100.1"), "rustc 1.100.1"), "1.100.1");
});

test("MSRV never accepts a different patch, minor, prerelease, or unusable executable", () => {
  for (const actual of ["rustc 1.99.0", "rustc 1.100.1", "rustc 1.101.0", "rustc 1.100.0-nightly (test)", ""]) {
    assert.throws(() => assertMinimumToolchain(sample, actual), /keep a separate MSRV lane/);
  }
});

test("the declaration must be present and canonical in workspace.package", () => {
  for (const input of [sample.replace("workspace.package", "package"), sample + 'rust-version = "1.100"\n',
    sample.replace('"1.100"', '"stable"'), sample.replace("rust-version", "version"),
    sample + '[workspace.package]\n']) {
    assert.throws(() => assertMinimumToolchain(input, stable), /one literal/);
  }
  assert.equal(assertMinimumToolchain(sample.replaceAll('"', "'").replaceAll("\n", "\r\n"), stable), "1.100.0");
});
