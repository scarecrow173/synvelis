import { describe, it } from "node:test";
import assert from "node:assert/strict";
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
  it("runs fmt, workflow lint, Clippy and prek only on Linux", () => {
    const v = job("verify");
    const mac = job("verify-macos");
    for (const [task, label] of [
      ["mise exec -- prek run --all-files", "Check config files with prek"],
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
  it("keeps per-OS type-check, native binary Link and GPUI scenario tests", () => {
    for (const j of ["verify", "verify-macos"]) {
      const block = job(j);
      for (const task of ["check-full", "test-full", "check-app-native",
        "build-app-native", "check-app-gpui", "test-app-gpui"]) {
        assert.ok(block.includes("run: mise run " + task), j + " missing " + task);
      }
      assert.ok(block.includes("gpui-test scenario tests:"), j + " missing test guard");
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
    ]);
    assert.ok(!/RUST_FONTCONFIG_DLOPEN\s*[:=]/.test(v), "verify must use the upstream explicit-link fontconfig path, not the dlopen opt-in");
  });

  it("pins Ubuntu-only sv895 telemetry around test-app-gpui and before the real-device lane", () => {
    const v = job("verify");
    const pre = v.indexOf("      - name: Capture pre-test-app-gpui resource snapshot (sv895)\n");
    const testStep = v.indexOf("      - name: Test synvelis-app gpui-test feature (mise run test-app-gpui)\n");
    const post = v.indexOf("      - name: Capture post-test-app-gpui resource snapshot (sv895)\n");
    const realDevice = v.indexOf("      - name: Test synvelis-recording real-device headless (mise run test-recording-real-device-headless)\n");
    for (const [name, at] of [["pre snapshot", pre], ["test-app-gpui", testStep], ["post snapshot", post], ["real-device headless", realDevice]]) {
      assert.ok(at >= 0, "missing " + name + " step");
    }
    assert.ok(pre < testStep, "pre snapshot must be before test-app-gpui");
    assert.ok(testStep < post, "post snapshot must follow test-app-gpui");
    assert.ok(post < realDevice, "real-device headless lane must remain after the gpui lane");

    const nextStepAt = (at) => {
      const next = v.indexOf("\n      - name:", at + 1);
      return next < 0 ? -1 : next + 1;
    };
    assert.equal(nextStepAt(pre), testStep, "pre snapshot must be the step immediately before test-app-gpui");
    assert.equal(nextStepAt(testStep), post, "post snapshot must be the step immediately after test-app-gpui");

    const stepAt = (at) => {
      const next = nextStepAt(at);
      return v.slice(at, next < 0 ? v.length : next);
    };
    const preStep = stepAt(pre);
    const postStep = stepAt(post);
    assert.ok(preStep.includes("if: matrix.os == 'ubuntu-latest'"), "pre snapshot is not Ubuntu-only");
    assert.ok(postStep.includes("if: always() && matrix.os == 'ubuntu-latest'"), "post snapshot must be Ubuntu-only and survive test failure");
    for (const [label, step] of [["pre", preStep], ["post", postStep]]) {
      for (const needle of [
        "set +e",
        "exit 0",
        "mise exec -- rustc --version --verbose",
        "rustc sysroot",
        "gcc-ld",
        "rust-lld",
        "cc -fuse-ld=lld -Wl,--version",
        "df -h .",
        "du -sh",
        "free -h",
        "nproc",
        "executable count",
        "total bytes",
      ]) {
        assert.ok(step.includes(needle), label + " snapshot missing " + needle);
      }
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
    assert.ok(lane.includes("install_args: --locked rust git-lfs node") && lane.includes("run: mise run test-msrv"), "MSRV lane must use locked Rust and run test-msrv");
    assert.doesNotMatch(lane, /install_args:[^\n]*rust@/, "do not install a second toolchain in the MSRV lane");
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

  it("uses an sccache release that preserves Windows rustc response files", () => {
    const versionAtLeast = (version, minimum) => {
      for (let i = 0; i < minimum.length; i++) {
        if (version[i] !== minimum[i]) return version[i] > minimum[i];
      }
      return true;
    };
    const minimum = [0, 20, 1];
    const workflow = readFileSync(new URL("../.github/workflows/ci.yml", import.meta.url), "utf8");
    const pins = [...workflow.matchAll(/uses: mozilla-actions\/sccache-action@[^\n]+\r?\n\s+with:\r?\n\s+version: "([^"]+)"/g)]
      .map((m) => m[1]);
    const ciLock = readFileSync(new URL("../mise.ci.lock", import.meta.url), "utf8");
    pins.push(ciLock.match(/^\[\[tools\.sccache\]\]\r?\nversion = "([^"]+)"/m)?.[1] ?? "");
    assert.match(ciLock, /^\[tools\.sccache\."platforms\.windows-x64"\]\r?\nchecksum = "sha256:[0-9a-f]{64}"/m);
    for (const pin of pins) {
      const version = pin.match(/^v?(\d+)\.(\d+)\.(\d+)$/)?.slice(1).map(Number);
      assert.ok(version && versionAtLeast(version, minimum), "Windows sccache must support rustc response files");
    }
    assert.equal(pins.length, 5);
  });
  it("permits remote compiler cache writes only from exact main Full CI", () => {
    const workflow = readFileSync(new URL("../.github/workflows/ci.yml", import.meta.url), "utf8");
    const gate = "github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' && vars.CI_SCCACHE_DISABLE != '1'";
    const sccacheSteps = workflow.split(/^      - name: /m).filter(s =>
      /^(Set up sccache|Export sccache GHA backend env|Verify sccache environment|sccache statistics)\s*\r?\n/.test(s));
    assert.equal(sccacheSteps.length, 16);
    for (const [index, step] of sccacheSteps.entries()) {
      const fallback = index === 0 ? " && (matrix.os != 'ubuntu-latest' || steps.mise-linux-sccache.outcome != 'success')" : "";
      assert.equal(step.split(/\r?\n/)[1], "        if: " + (step.startsWith("sccache statistics") ? "always() && " : "") + gate + fallback);
    }
    assert.match(workflow, /core\.exportVariable\('ACTIONS_CACHE_SERVICE_V2', 'on'\)/);
    const [firstExporter] = sccacheSteps.filter(step => step.startsWith("Export sccache GHA backend env"));
    const script = firstExporter.split("          script: |\n")[1].split("\n")
      .filter(line => line.startsWith("            ")).map(line => line.slice(12)).join("\n");
    const exportCache = new Function("process", "core", script);
    // An optional Mise install can fail after installing shims; the original
    // Mozilla fallback must give Cargo the real binary, not a hidden (invalid) shim.
    for (const [env, binary] of [
      [{ RUNNER_OS: "Linux", CI_SCCACHE_BIN: "/mise/sccache", SCCACHE_PATH: "/mozilla/sccache" }, "/mise/sccache"],
      [{ RUNNER_OS: "Linux", SCCACHE_PATH: "/mozilla/sccache" }, "/mozilla/sccache"],
      [{ RUNNER_OS: "Windows", SCCACHE_PATH: "C:/mozilla/sccache.exe" }, "sccache"],
    ]) {
      const values = Object.create(null);
      exportCache({ env }, { info() {}, exportVariable(k, v) { values[k] = v; } });
      assert.equal(values.RUSTC_WRAPPER, binary);
    }
    assert.equal(sccacheSteps.filter(s => s.includes("SCCACHE_GHA_RW_MODE', 'READ_WRITE'")).length, 4);
    const manual = readFileSync(new URL("../.github/workflows/virtual-endpoint-consumer-acceptance.yml", import.meta.url), "utf8");
    assert.doesNotMatch(manual, /mozilla-actions\/sccache-action|SCCACHE_GHA_|ACTIONS_RUNTIME_TOKEN|ACTIONS_RESULTS_URL/);
    assert.match(manual, /install_args: --locked sccache/);
    assert.match(manual, /\(& mise which sccache\)\.Trim\(\)/);
    assert.match(manual, /"RUSTC_WRAPPER=\$bin"/);
  });
  it("uses the standard Mise cache with matching Linux tools and only trusted Full saves", () => {
    const load = name => readFileSync(new URL("../.github/workflows/" + name, import.meta.url), "utf8");
    const setups = yaml => yaml.split(/^      - (?:name|uses): /m)
      .filter(step => /^        uses: jdx\/mise-action@/m.test(step));
    const saveMain = "${{ github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' }}";
    const full = load("ci.yml");
    const fast = load("pr-fast-check.yml");
    for (const [name, yaml, count, writers] of [
      ["Full", full, 10, 8], ["PR", fast, 2, 0], ["Daily", load("daily-ci.yml"), 1, 0],
      ["Windows acceptance", load("virtual-endpoint-consumer-acceptance.yml"), 2, 0],
    ]) {
      assert.doesNotMatch(yaml, /^ +(?:mise trust|mise install)\b/m, name);
      assert.doesNotMatch(yaml, /downloads-cas|uses: actions\/cache\/(?:restore|save)/, name);
      const parts = setups(yaml);
      assert.equal(parts.length, count, name);
      for (const step of parts) {
        assert.match(step, /^        uses: jdx\/mise-action@[a-f0-9]{40} # v5\.2\.0$/m);
        assert.match(step, /^          install: true$/m);
        assert.match(step, /^          install_args: (?:--locked |\$\{\{ [^\n]+--locked )/m);
        assert.match(step, /^          cache_save_post: false$/m);
        assert.match(step, /^          github_token: ''\n          persist_github_token: false$/m);
        assert.ok(step.includes("          cache_save: false\n") ||
          (name === "Full" && step.includes("          cache_save: " + saveMain + "\n")), name);
      }
      assert.equal(parts.filter(step => step.includes("          cache_save: " + saveMain + "\n")).length, writers, name);
    }
    assert.match(full, /^        os: \[ubuntu-latest, windows-latest\]$/m);
    assert.match(fast, /^    runs-on: ubuntu-latest$/m);
    assert.match(full, /^  MISE_ENV: ci$/m);
    assert.match(fast, /^  MISE_ENV: ci$/m);
    const chooseShared = yaml => setups(yaml).find(step => step.includes("id: mise-shared"));
    const matchInputs = /^ +(?:uses|MISE_ENABLE_TOOLS|working_directory|version|install|install_args|cache|mise_dir|cache_key_prefix|cache_max_age_days): .+$/gm;
    assert.deepEqual(chooseShared(full).match(matchInputs), chooseShared(fast).match(matchInputs));
    for (const yaml of [full, fast]) {
      const fallback = setups(yaml).find(step => step.startsWith("Install required Rust and Node without the shared cache"));
      assert.match(fallback, /^        if: (?:matrix\.os == 'ubuntu-latest' && )?steps\.mise-shared\.outcome == 'failure'$/m);
      assert.match(fallback, /^          install_args: --locked rust node\n          cache: false\n          cache_save: false$/m);
    }
    const extra = setups(full).find(step => step.startsWith("Install Full-only Linux verification tools"));
    assert.match(extra, /^          install_args: --locked prek git-lfs actionlint\n          cache: false\n          cache_save: false$/m);
  });

});
