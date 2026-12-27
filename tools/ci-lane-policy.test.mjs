import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { runFixtureTest } from "./run-fixture-test.mjs";

describe("CI workflow: Linux-only shared lint with native OS-L1 coverage", () => {
  const ci = readFileSync(new URL("../.github/workflows/ci.yml", import.meta.url), "utf8");
  function job(id) {
    const start = ci.indexOf("\n  " + id + ":\n");
    assert.ok(start >= 0, "missing job " + id);
    const rest = ci.slice(start + 1);
    const next = rest.slice(1).search(/\n  [A-Za-z][\w-]*:\n/);
    return next < 0 ? rest : rest.slice(0, next + 1);
  }
  function stepBlock(block, label) {
    const from = block.indexOf("      - name: " + label + "\n");
    assert.ok(from >= 0, "missing step: " + label);
    const to = block.indexOf("\n      - name:", from + 1);
    return block.slice(from, to < 0 ? block.length : to);
  }
  it("runs fmt, workflow lint, Clippy and prek only on Linux", () => {
    const v = job("verify");
    const mac = job("verify-macos");
    for (const [task, label] of [
      ["prek run --all-files", "Check config files with prek"],
      ["mise run lint-actions", "Lint workflows (mise run lint-actions)"],
      ["mise run fmt-check", "Check formatting (mise run fmt-check)"],
      ["mise run lint-full", "Lint workspace (mise run lint-full)"],
      ["mise run lint-app-native", "Lint synvelis-app native feature (mise run lint-app-native)"],
      ["mise run lint-app-gpui", "Lint synvelis-app gpui-test feature (mise run lint-app-gpui)"],
    ]) {
      const from = v.indexOf("      - name: " + label + "\n");
      assert.ok(from >= 0, "missing Linux step: " + label);
      const to = v.indexOf("\n      - name:", from + 1);
      const step = v.slice(from, to < 0 ? v.length : to);
      assert.ok(step.includes("if: matrix.os == 'ubuntu-latest'"), label + " not Linux-only");
      assert.ok(step.includes("run: " + task), label + " task mismatch");
      assert.ok(!mac.includes("run: " + task), task + " duplicated in macOS");
    }
  });
  it("keeps non-Linux type-check, native binary Link and GPUI scenario tests", () => {
    const checks = [
      "Type-check workspace (mise run check-full)",
      "Check synvelis-app native feature (mise run check-app-native)",
      "Check synvelis-app gpui-test feature (mise run check-app-gpui)",
    ];
    for (const j of ["verify", "verify-macos"]) {
      const block = job(j);
      for (const task of ["check-full", "test-full", "check-app-native",
        "build-app-native", "check-app-gpui", "test-app-gpui"]) {
        assert.ok(block.includes("run: mise run " + task), j + " missing " + task);
      }
      assert.ok(block.includes("gpui-test scenario tests:"), j + " missing test guard");
      for (const label of checks) {
        const part = stepBlock(block, label);
        if (j === "verify") assert.ok(part.includes("if: matrix.os != 'ubuntu-latest'"), label + " still runs on Linux");
        else assert.doesNotMatch(part, /^        if: matrix\.os/m, label + " lost macOS coverage");
      }
    }
  });

  it("pins Linux Clippy coverage to the same Cargo scope as the skipped checks", () => {
    const mise = readFileSync(new URL("../mise.toml", import.meta.url), "utf8");
    const scope = (name) => {
      const at = mise.indexOf("[tasks." + name + "]\n");
      assert.ok(at >= 0, "missing tasks." + name);
      const next = mise.indexOf("\n[tasks.", at + 1);
      const block = mise.slice(at, next < 0 ? mise.length : next);
      const run = block.match(/^run = 'cargo (check|clippy) (.+?)'$/m);
      assert.ok(run, name + " is not a single-quote cargo check/clippy task");
      return {
        command: run[1],
        raw: run[2],
        args: run[2]
          .replace(/\{% if.*?endif %\}/g, " <ci-profile> ")
          .replace(/ -- -D warnings$/, "")
          .split(/\s+/)
          .filter(Boolean)
          .sort(),
      };
    };
    for (const [check, lint] of [
      ["check-full", "lint-full"],
      ["check-app-native", "lint-app-native"],
      ["check-app-gpui", "lint-app-gpui"],
    ]) {
      const checkScope = scope(check);
      const lintScope = scope(lint);
      assert.equal(checkScope.command, "check", check + " must remain cargo check");
      assert.equal(lintScope.command, "clippy", lint + " must remain cargo clippy");
      assert.ok(lintScope.raw.endsWith(" -- -D warnings"), lint + " must deny warnings");
      assert.deepEqual(lintScope.args, checkScope.args, check + " and " + lint + " Cargo scopes differ");
    }
  });

  it("pins the direct Linux native build dependencies needed before check-app-native", () => {
    const v = job("verify");
    const installAt = v.indexOf("      - name: Install Linux audio/GPUI native dependencies\n");
    const checkAt = v.indexOf("      - name: Check synvelis-app native feature (mise run check-app-native)\n");
    assert.ok(installAt >= 0, "missing Linux native dependency install step");
    assert.ok(checkAt >= 0, "missing check-app-native step");
    assert.ok(installAt < checkAt, "native dependencies must install before check-app-native");
    const next = v.indexOf("\n      - name:", installAt + 1);
    const step = v.slice(installAt, next < 0 ? v.length : next);
    assert.ok(step.includes("if: runner.os == 'Linux'"), "native dependency install is not Linux-only");
    const normalized = step.replace(/\\r?\n\s*/g, " ");
    const command = normalized.match(/sudo apt-get install -y --no-install-recommends ([^\n]+)/);
    assert.ok(command, "native dependency install command changed shape");
    assert.deepEqual(command[1].trim().split(/\s+/), [
      "pkg-config",
      "libfontconfig-dev",
      "libxcb1-dev",
      "libxkbcommon-dev",
      "libxkbcommon-x11-dev",
      "libasound2-dev",
      "libvulkan1",
      "mesa-vulkan-drivers",
    ]);
    assert.ok(!/RUST_FONTCONFIG_DLOPEN\s*[:=]/.test(v), "verify must use the upstream explicit-link fontconfig path, not the dlopen opt-in");
  });

  it("retains GPUI before the real-device headless lane, without obsolete snapshots", () => {
    for (const role of ["verify", "verify-macos"]) {
      const v = job(role);
      const gpui = v.indexOf("      - name: Test synvelis-app gpui-test feature (mise run test-app-gpui)\n");
      const real = v.indexOf("      - name: Test synvelis-recording real-device headless (mise run test-recording-real-device-headless)\n");
      assert.ok(gpui >= 0 && real > gpui, role);
      assert.doesNotMatch(v, /resource snapshot \(sv895\)/);
    }
  });

  it("keeps target/ci as the reusable CI-profile cache before native feature lanes", () => {
    const v = job("verify");
    const testStep = v.indexOf("      - name: Test workspace (mise run test-full)\n");
    const nativeStep = v.indexOf("      - name: Check synvelis-app native feature (mise run check-app-native)\n");
    assert.ok(testStep >= 0, "missing test-full step");
    assert.ok(nativeStep >= 0, "missing check-app-native step");
    assert.ok(testStep < nativeStep, "test-full must remain before check-app-native");
    assert.ok(!v.includes("Clean up target/ci before native feature lanes"), "obsolete target/ci cleanup step remains");
    assert.ok(!v.includes("rm -rf -- target/ci"), "verify must not delete the reusable CI-profile cache");
    assert.ok(!v.includes("target/ci still exists after cleanup"), "obsolete cleanup failure contract remains");
  });

  it("reclaims only the completed app builds between Linux GPUI and uitest", () => {
    const v = job("verify");
    const cleanup = stepBlock(v, "Reclaim completed synvelis-app builds");
    const at = v.indexOf(cleanup);
    assert.ok(v.slice(0, at).includes("run: mise run test-app-gpui"));
    assert.ok(v.slice(at).includes("run: mise run lint-app-uitest"));
    assert.match(cleanup, /^        if: matrix\.os == 'ubuntu-latest'$/m);
    assert.match(cleanup, /^        run: cargo clean --locked --profile ci -p synvelis-app$/m);
  });

  it("keeps gpui-test guard selection unchanged while aligning the cargo profile", () => {
    for (const j of ["verify", "verify-macos"]) {
      const block = job(j);
      const at = block.indexOf("      - name: Require non-empty gpui-test scenario selection\n");
      assert.ok(at >= 0, j + " missing gpui-test guard");
      const next = block.indexOf("\n      - name:", at + 1);
      const step = block.slice(at, next < 0 ? block.length : next);
      assert.ok(step.includes("cargo_profile_args+=(--profile ci)"), j + " guard does not use the CI profile");
      assert.ok(step.includes("--test scenario_gpui -- --list"), j + " guard test selection changed");
      assert.ok(!step.includes("--skip"), j + " guard must not gain a skip filter");
    }
  });

  for (const useCi of [true, false]) {
    it(`keeps the uitest and product builds on the ${useCi ? "CI" : "local"} Cargo profile`, () => {
      const env = { ...process.env, MISE_TASK_SHOW_FULL_CMD: "1", MISE_OFFLINE: "1", MISE_ENABLE_TOOLS: "node" };
      if (useCi) env.MISE_ENV = "ci";
      else delete env.MISE_ENV;
      const plan = spawnSync("mise", [
        "run", "--dry-run", "lint-app-uitest", ":::", "test-app-uitest",
        ":::", "test-app-product-headless", ":::", "test-app-product-offscreen",
      ], { cwd: new URL("../", import.meta.url), env, encoding: "utf8" });
      assert.equal(plan.status, 0, plan.error?.message ?? plan.stderr);
      const commands = plan.stdout + plan.stderr;
      // The wrapper's profile token selects both the locked fixtures and the tests.
      const lane = useCi ? "app ci" : "app";
      assert.ok(commands.includes(`node tools/run-fixture-test.mjs ${lane} --features uitest`), commands);
      const direct = commands.match(/cargo (?:clippy|test) [^\r\n]+/gu) ?? [];
      assert.equal(direct.length, 4, "expected lint, headless, offscreen list and offscreen run");
      for (const command of direct) {
        assert.equal(command.split(" -- ")[0].includes(" --profile ci"), useCi, command);
      }
    });
  }

  it("keeps the MSRV workspace test on the CI profile only under MISE_ENV=ci", () => {
    const mise = readFileSync(new URL("../mise.toml", import.meta.url), "utf8");
    const at = mise.indexOf("[tasks.test-msrv]\n");
    assert.ok(at >= 0, "missing tasks.test-msrv");
    const next = mise.indexOf("\n[tasks.", at + 1);
    const task = mise.slice(at, next < 0 ? mise.length : next);
    const read = path => readFileSync(new URL("../" + path, import.meta.url), "utf8");
    const msrv = read("Cargo.toml").match(/^rust-version = "(\d+\.\d+)"$/m)?.[1];
    assert.ok(msrv, "missing workspace rust-version");
    assert.equal(read("docker/webdav-probe/Cargo.toml").match(/^rust-version = "([^"]+)"$/m)?.[1], msrv);
    const pin = msrv + ".0";
    assert.ok(mise.includes('rust = { version = "' + pin + '"'), "development pin must match MSRV");
    const lock = read("mise.lock").split("[[tools.rust]]\n")[1]?.split("\n\n")[0];
    assert.ok(lock?.includes('version = "' + pin + '"') && lock.includes('specifiers = ["' + pin + '"]'), "mise.lock Rust drift");
    const lane = job("msrv-verify");
    assert.ok(lane.includes("tools: rust git-lfs node") && lane.includes("run: mise run test-msrv"), "MSRV lane must use locked Rust and run test-msrv");
    assert.doesNotMatch(lane, /tools:[^\n]*rust@/, "do not install a second toolchain in the MSRV lane");
    assert.ok(task.includes("mise exec rust@" + pin + " -- node tools/run-fixture-test.mjs workspace"), "MSRV toolchain or workspace test entry changed");
    assert.ok(task.includes('{% if env.MISE_ENV is defined and env.MISE_ENV == "ci" %} ci{% endif %}'), "test-msrv must pass the CI profile only in CI");
    const env = {
      RUVIFORM_PLUGIN_DOCK_TEST_VST3: "vst3",
      RUVIFORM_PLUGIN_DOCK_TEST_CLAP: "clap",
      SYNVELIS_TIM03_REAL_ABI_VST3: "vst3",
      SYNVELIS_TIM03_REAL_ABI_CLAP: "clap",
      SYNVELIS_PLUGIN_REGISTRY_VST3: "vst3",
      SYNVELIS_PLUGIN_REGISTRY_CLAP: "clap",
      SYNVELIS_TIM03_L1_VST3_RUNNER: "vst3-runner",
      SYNVELIS_TIM03_L1_CLAP_RUNNER: "clap-runner",
    };
    for (const profile of [undefined, "ci"]) {
      let selectedArgs;
      runFixtureTest("workspace", profile, {
        env, runTest: (args) => { selectedArgs = args; },
        buildFixtures: () => assert.fail("workflow argument test must not build Rust fixtures"),
      });
      assert.deepEqual(selectedArgs, ["test", "--locked", "--workspace", ...(profile ? ["--profile", "ci"] : [])]);
    }
    assert.ok(task.includes("CARGO_INCREMENTAL"), "test-msrv must pin CI incremental compilation off");
  });

  it("uses the shared locked toolchain once and only canonical main verification can seed", () => {
    const version = "d6d1f54d19dac43678409b2626738dc922953ee1";
    const saveMain = "${{ github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' }}";
    const load = name => readFileSync(new URL("../.github/workflows/" + name, import.meta.url), "utf8");
    for (const [id, yaml, guard, writer] of [
      ...["verify", "verify-macos", "gw10-verify", "msrv-verify"].map(id => [
        id, job(id), "Verify actual checkout SHA (v10)", ["verify", "verify-macos"].includes(id),
      ]),
      ["Daily", load("daily-ci.yml"), "Verify actual dispatcher checkout", false],
    ]) {
      assert.doesNotMatch(yaml, /jdx\/mise-action|mozilla-actions\/sccache-action|mise_dir|cache_save_post|^ +mise install\b/m, id);
      const steps = yaml.split(/^      - name: /m);
      const setups = steps.filter(step => step.includes("/actions/setup-ci-toolchain@"));
      assert.match(setups.join("\n"), new RegExp("/actions/setup-ci-toolchain@" + version + "\n"), id);
      assert.equal(setups.length, 1, id);
      assert.equal(setups[0], steps[steps.findIndex(step => step.startsWith(guard + "\n")) + 1], id);
      assert.match(setups[0], /^          mise_version: '?2026\.12\.13'?$/m, id);
      assert.ok(setups[0].includes("          cache_save: " + (writer ? saveMain : "'false'") + "\n"), id);
      assert.doesNotMatch(setups[0], /continue-on-error|cache_key_prefix/);
    }
    assert.match(job("verify"), /'rust sccache git-lfs node prek actionlint cargo-nextest cargo-machete'/);
    assert.match(job("verify-macos"), /tools: rust sccache git-lfs node/);
    assert.match(job("gw10-verify"), /tools: rust sccache git-lfs/);
    assert.match(job("msrv-verify"), /cargo_cache_suffix: msrv/);
    const daily = load("daily-ci.yml");
    assert.match(daily, /^          tools: node$/m);
    assert.match(daily, /^          restore_cargo_cache: 'false'$/m);
    assert.match(daily, /^  MISE_ENV: ci$/m);
    const manual = load("virtual-endpoint-consumer-acceptance.yml");
    assert.doesNotMatch(manual, /compiler-cache\.cjs|SCCACHE_GHA_|ACTIONS_RUNTIME_TOKEN|ACTIONS_RESULTS_URL/);
    assert.match(manual, /\(& mise which sccache\)\.Trim\(\)/);
    assert.match(manual, /"RUSTC_WRAPPER=\$bin"/);
    assert.match(manual, /\.\/\.github\/actions\/ruviform-dep-access/);
    const pins = readFileSync(new URL("../mise.ci.lock", import.meta.url), "utf8");
    assert.match(pins, /^version = "0\.20\.1"$/m, "Windows rustc response-file handling");
    for (const platform of ["linux-x64", "macos-arm64", "macos-x64", "windows-x64"]) {
      assert.ok(pins.includes('[tools.sccache."platforms.' + platform + '"]\nchecksum = "sha256:'), platform);
    }
  });

  it("uses shared compiler and dependency access; audits remain explicit in the Linux verify leg", () => {
    const v = job("verify");
    const compilerPin = "d6d1f54d19dac43678409b2626738dc922953ee1";
    const dependencyPin = "d6d1f54d19dac43678409b2626738dc922953ee1";
    for (const [id, mode] of [["verify", "auto"], ["verify-macos", "auto"], ["gw10-verify", "read-only"]]) {
      const block = job(id);
      assert.ok(block.includes("uses: scarecrow173/actions/actions/compiler-cache@" + compilerPin), id);
      assert.ok(block.includes("          mode: " + mode + "\n"), id);
      assert.match(block, /^          namespace: synvelis-v1-\$\{\{ runner\.os \}\}$/m, id);
    }
    for (const id of ["verify", "verify-macos", "gw10-verify", "msrv-verify"]) {
      const block = job(id);
      assert.ok(block.includes("scarecrow173/actions/actions/ruviform-dep-access@" + dependencyPin), id);
      assert.match(block, /^          deploy_key: \$\{\{ github\.event_name == 'workflow_dispatch' && github\.ref == 'refs\/heads\/main' && secrets\.CROSS_REPO_DEPLOY_KEY \|\| '' \}\}$/m, id);
      assert.match(block, /^          verify_lockfile: 'true'$/m, id);
    }
    assert.doesNotMatch(ci, /compiler-cache\.cjs|ACTIONS_RUNTIME_TOKEN|ACTIONS_RESULTS_URL|url\."git@github\.com/);
    assert.match(v, /name: Audit unused Rust dependencies \(cargo machete\)\n        if: matrix\.os == 'ubuntu-latest'\n        id: machete\n        run: cargo machete/);
    assert.match(v, /name: Record Rust build audit\n        if: always\(\) && matrix\.os == 'ubuntu-latest'\n        continue-on-error: true/);
    assert.match(v, /name: Upload Cargo timing report[\s\S]+retention-days: 14/);
  });
});
