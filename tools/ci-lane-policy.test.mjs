import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import compilerCache from "./ci/compiler-cache.cjs";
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

  it("uses one standards-based locked setup after checkout proof, with one cache key", () => {
    const key = "mise-ci-v1-{{platform}}-{{version}}-${{ hashFiles('mise.toml', 'mise.lock', 'mise.ci.toml', 'mise.ci.lock') }}";
    const saveMain = "${{ github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' }}";
    const load = name => readFileSync(new URL("../.github/workflows/" + name, import.meta.url), "utf8");
    const targets = [
      ...["verify", "verify-macos", "rt-verify", "gw10-verify", "gw10-verify-macos", "msrv-verify", "dep-guard"].map(id => [
        id, job(id), ["verify", "verify-macos"].includes(id), "Verify actual checkout SHA (v3)",
      ]),
      ["Windows acceptance", load("virtual-endpoint-consumer-acceptance.yml"), false, "Verify target SHA fail-closed"],
    ];
    for (const [id, yaml, writer, guard] of targets) {
      assert.doesNotMatch(yaml, /mozilla-actions\/sccache-action|^ +(?:mise_dir|cache_key_prefix|add_shims_to_path|cache_save_post: true):|^ +(?:mise trust|mise install)\b/m, id);
      const steps = yaml.split(/^      - name: /m);
      const installs = steps.filter(step => /^        uses: jdx\/mise-action@/m.test(step));
      assert.equal(installs.length, 1, id);
      const [install] = installs;
      assert.equal(install, steps[steps.findIndex(step => step.startsWith(guard + "\n")) + 1], id);
      assert.doesNotMatch(install, /continue-on-error|^          env: false/m, id);
      assert.match(install, /^          install: true$/m, id);
      assert.match(install, /^          install_args: (?:--locked |\$\{\{ [^\n]+--locked )/m, id);
      assert.match(install, /^          cache: true$/m, id);
      assert.ok(install.includes("          cache_key: " + key + "\n"), id);
      assert.ok(install.includes("          cache_save: " + (writer ? saveMain : "false") + "\n"), id);
      assert.match(install, /^          cache_save_post: false$/m, id);
      assert.match(install, /^          github_token: ''\n          persist_github_token: false$/m, id);
    }
    const pr = load("pr-fast-check.yml");
    const sharedSetups = pr.split(/^      - name: /m)
      .filter(step => /^        uses: scarecrow173\/actions\/actions\/setup-ci-toolchain@[a-f0-9]{40}$/m.test(step));
    assert.equal(sharedSetups.length, 1);
    assert.equal(pr.split(/^      - name: /m).findIndex(step => step.startsWith("Verify actual PR merge checkout\n")) + 1,
      pr.split(/^      - name: /m).indexOf(sharedSetups[0]));
    assert.match(sharedSetups[0], /^          cache_save: 'false'\n          restore_cargo_cache: 'false'\n          mise_version: '2026\.12\.13'$/m);
    assert.doesNotMatch(pr, /jdx\/mise-action|github-script|mise_dir|^ +mise install\b/m);
    assert.match(load("pr-fast-check.yml"), /^    runs-on: ubuntu-latest$/m);
    assert.match(load("daily-ci.yml"), /^    runs-on: ubuntu-latest$/m);
    const daily = load("daily-ci.yml");
    const dailySteps = daily.split(/^      - name: /m);
    const dailySetup = dailySteps.filter(step => /^        uses: scarecrow173\/actions\/actions\/setup-ci-toolchain@[a-f0-9]{40}$/m.test(step));
    assert.equal(dailySetup.length, 1);
    assert.equal(dailySetup[0], dailySteps[dailySteps.findIndex(step => step.startsWith("Verify actual dispatcher checkout\n")) + 1]);
    assert.match(dailySetup[0], /^          tools: node\n          mise_version: '2026\.12\.13'\n          cache_save: 'false'\n          restore_cargo_cache: 'false'$/m);
    assert.doesNotMatch(daily, /jdx\/mise-action|mise_dir|^ +mise install\b/m);
    assert.match(daily, /^  MISE_ENV: ci$/m);
    assert.match(job("verify"), /--locked rust sccache git-lfs node prek actionlint/);
    assert.match(job("verify-macos"), /--locked rust sccache git-lfs node/);
    assert.match(job("gw10-verify"), /--locked rust sccache git-lfs\n/);
    assert.match(job("rt-verify"), /--locked rust git-lfs\n/);
    const manual = load("virtual-endpoint-consumer-acceptance.yml");
    assert.doesNotMatch(manual, /compiler-cache\.cjs|SCCACHE_GHA_|ACTIONS_RUNTIME_TOKEN|ACTIONS_RESULTS_URL/);
    assert.match(manual, /\(& mise which sccache\)\.Trim\(\)/);
    assert.match(manual, /"RUSTC_WRAPPER=\$bin"/);
    const pin = readFileSync(new URL("../mise.ci.lock", import.meta.url), "utf8");
    assert.match(pin, /^version = "0\.20\.1"$/m, "Windows rustc response-file handling");
    for (const platform of ["linux-x64", "macos-arm64", "macos-x64", "windows-x64"]) {
      assert.ok(pin.includes('[tools.sccache."platforms.' + platform + '"]\nchecksum = "sha256:'), platform);
    }
  });
  it("starts just the appropriate compiler daemon and confines runtime credentials to that start", async (test) => {
    for (const [label, event, ref, jobId, os, expected, fault] of [
      ["main Linux primary producer", "workflow_dispatch", "refs/heads/main", "verify", "Linux", "READ_WRITE"],
      ["main macOS producer", "workflow_dispatch", "refs/heads/main", "verify-macos", "macOS", "READ_WRITE"],
      ["matching tag is not main", "workflow_dispatch", "refs/tags/main", "verify", "Windows", "READ_ONLY"],
      ["GW10 is not a producer", "workflow_dispatch", "refs/heads/main", "gw10-verify", "Linux", "READ_ONLY"],
      ["ordinary PR is read-only", "pull_request", "refs/pull/9/merge", "linux", "Linux", "READ_ONLY"],
      ["misconfigured remote falls back", "pull_request", "refs/pull/9/merge", "linux", "Linux", "local", "mode"],
      ["no credential falls back", "pull_request", "refs/pull/9/merge", "linux", "Linux", "local", "token"],
      ["unresolved absolute tool is not enabled", "pull_request", "refs/pull/9/merge", "linux", "Linux", undefined, "relative"],
      ["unexpected successful read-only write rejects evidence", "pull_request", "refs/pull/9/merge", "linux", "Linux", "READ_ONLY", "write"],
    ]) {
      await test.test(label, async (t) => {
        const temp = mkdtempSync(join(tmpdir(), "syn-compiler-cache-"));
        t.after(() => rmSync(temp, { recursive: true, force: true }));
        const bin = join(temp, "sccache");
        const resulting = {}, outputs = {}, remoteStarts = [];
        const env = {
          RUNNER_TEMP: temp, GITHUB_EVENT_NAME: event, GITHUB_REF: ref, GITHUB_JOB: jobId, RUNNER_OS: os,
          ACTIONS_RUNTIME_TOKEN: fault === "token" ? "" : "mock",
          ACTIONS_RESULTS_URL: "https://example.invalid",
          GITHUB_TOKEN: "must-not-inherit", INPUT_GITHUB_TOKEN: "must-not-inherit",
          SCCACHE_GHA_RW_MODE: "must-not-inherit",
          GIT_SSH_COMMAND: "must-not-inherit", SSH_AUTH_SOCK: "must-not-inherit", SSH_AGENT_PID: "must-not-inherit",
        };
        const noCredentials = (passed) => {
          assert.equal(passed.ACTIONS_RUNTIME_TOKEN, undefined);
          assert.equal(passed.ACTIONS_RESULTS_URL, undefined);
          assert.equal(passed.GITHUB_TOKEN, undefined);
          assert.equal(passed.INPUT_GITHUB_TOKEN, undefined);
          for (const key of ["GIT_SSH_COMMAND", "SSH_AUTH_SOCK", "SSH_AGENT_PID"]) assert.equal(passed[key], undefined);
        };
        let effective;
        const core = {
          warning() {}, info() {}, setSecret() {},
          exportVariable(k,v) { resulting[k] = v; },
          setOutput(k,v) { outputs[k] = v; },
        };
        const exec = {
          async exec(command, [argument], { env: passed }) {
            assert.equal(command, bin);
            assert.equal(passed.GITHUB_TOKEN, undefined);
            assert.equal(passed.INPUT_GITHUB_TOKEN, undefined);
          for (const key of ["GIT_SSH_COMMAND", "SSH_AUTH_SOCK", "SSH_AGENT_PID"]) assert.equal(passed[key], undefined);
            if (argument === "--start-server" && passed.ACTIONS_RUNTIME_TOKEN) {
              assert.equal(passed.SCCACHE_GHA_VERSION, "synvelis-v1-" + os);
              assert.equal(passed.ACTIONS_CACHE_SERVICE_V2, "on");
              remoteStarts.push(passed.SCCACHE_GHA_RW_MODE);
              effective = fault === "mode" ? "READ_WRITE" : passed.SCCACHE_GHA_RW_MODE;
            } else {
              noCredentials(passed);
              if (argument === "--start-server") effective = "local";
            }
          },
          async getExecOutput(command, args, { env: passed }) {
            noCredentials(passed);
            if (command === "mise") {
              assert.deepEqual(args, ["which","sccache"]);
              return { stdout: fault === "relative" ? "sccache" : bin + "\n" };
            }
            assert.equal(command, bin);
            return { stdout: JSON.stringify({
              cache_location: effective === "local" ? "Local disk: temp" : "ghac, name",
              effective_cache_mode: effective === "READ_WRITE" ? "ReadWrite" : "ReadOnly",
              stats: { cache_writes: fault === "write" ? 1 : 0 },
            }) };
          },
        };
        await compilerCache.start({ core, exec, env });
        assert.equal(outputs.mode, expected);
        assert.equal(resulting.RUSTC_WRAPPER, expected ? bin : undefined);
        assert.doesNotMatch(Object.keys(resulting).join(" "), /ACTIONS_|TOKEN/);
        assert.deepEqual(remoteStarts, ["token","relative"].includes(fault) ? [] :
          [expected === "READ_WRITE" ? "READ_WRITE" : "READ_ONLY"]);
        const res = compilerCache.report({ core, exec, mode: expected, env: { ...env, ...resulting } });
        if (fault === "write") await assert.rejects(res, /write count/); else await res;
        if (expected) {
          await assert.rejects(
            compilerCache.report({ core, exec, mode: expected, env: { ...env, ...resulting, RUSTC_WRAPPER: "sccache" } }),
            /missing its verified executable/,
          );
        }
      });
    }
  });
});
