'use strict';

const { writeFileSync } = require('node:fs');
const path = require('node:path');

const inheritedSecretOrCache = /^(?:ACTIONS_|INPUT_|SCCACHE_|(?:MISE_GITHUB|GITHUB|GH)_TOKEN$|GIT_SSH_COMMAND$|SSH_(?:AUTH_SOCK|AGENT_PID)$)/i;

function cleanEnv(env) {
  return Object.fromEntries(Object.entries(env).filter(([key]) => !inheritedSecretOrCache.test(key)));
}

function modeFor({ GITHUB_EVENT_NAME, GITHUB_REF, GITHUB_JOB }) {
  return GITHUB_EVENT_NAME === 'workflow_dispatch' && GITHUB_REF === 'refs/heads/main' &&
    (GITHUB_JOB === 'verify' || GITHUB_JOB === 'verify-macos')
    ? 'READ_WRITE'
    : 'READ_ONLY';
}

function matchesMode(stats, mode) {
  if (mode === 'local') return /^Local disk:/i.test(stats.cache_location);
  return /^ghac(?:,|$)/i.test(stats.cache_location) &&
    stats.effective_cache_mode === (mode === 'READ_WRITE' ? 'ReadWrite' : 'ReadOnly');
}

async function status(exec, binary, env) {
  const result = await exec.getExecOutput(binary, ['--show-stats', '--stats-format=json'], { env, silent: true });
  return JSON.parse(result.stdout);
}

async function start({ core, exec, env = process.env }) {
  const local = cleanEnv(env);
  const { stdout } = await exec.getExecOutput('mise', ['which', 'sccache'], { env: local, silent: true });
  const binary = stdout.trim();
  if (!path.isAbsolute(binary) || /[\r\n]/.test(binary)) {
    core.warning('Compiler cache NotRun: Mise did not resolve an absolute sccache executable.');
    return;
  }

  // Keep ambient settings from silently selecting a different remote backend.
  const config = path.join(local.RUNNER_TEMP, 'synvelis-ci-sccache.toml');
  writeFileSync(config, '');
  local.SCCACHE_CONF = config;

  let mode;
  const { ACTIONS_RUNTIME_TOKEN: token, ACTIONS_RESULTS_URL: endpoint, RUNNER_OS: os } = env;
  const wanted = modeFor(env);
  if (token && endpoint && ['Linux', 'Windows', 'macOS'].includes(os)) {
    core.setSecret(token);
    const remote = { ...local, ACTIONS_RUNTIME_TOKEN: token, ACTIONS_RESULTS_URL: endpoint,
      ACTIONS_CACHE_SERVICE_V2: 'on', SCCACHE_GHA_VERSION: `synvelis-v1-${os}`, SCCACHE_GHA_RW_MODE: wanted };
    try {
      // Only this daemon-start child receives credentials; even status uses the clean environment.
      await exec.exec(binary, ['--start-server'], { env: remote });
      if (matchesMode(await status(exec, binary, local), wanted)) mode = wanted;
    } catch {
      core.warning('Remote compiler cache unavailable; trying a local daemon.');
    }
  }
  if (!mode) {
    await exec.exec(binary, ['--stop-server'], { env: local, ignoreReturnCode: true });
    await exec.exec(binary, ['--start-server'], { env: local });
    if (matchesMode(await status(exec, binary, local), 'local')) mode = 'local';
  }
  if (!mode) {
    await exec.exec(binary, ['--stop-server'], { env: local, ignoreReturnCode: true });
    core.warning('Compiler cache NotRun; compilation will run uncached.');
    return;
  }
  core.exportVariable('SCCACHE_CONF', config);
  core.exportVariable('RUSTC_WRAPPER', binary);
  core.setOutput('mode', mode);
  core.info(`Compiler cache mode: ${mode}`);
}

async function report({ core, exec, mode, env = process.env }) {
  const { RUSTC_WRAPPER: binary, SCCACHE_CONF: config } = env;
  if (!mode) {
    core.info('Compiler cache NotRun; see compilation and verification separately.');
    return;
  }
  if (!['READ_ONLY', 'READ_WRITE', 'local'].includes(mode) ||
      !path.isAbsolute(binary ?? '') || !path.isAbsolute(config ?? '')) {
    throw new Error('Active compiler cache is missing its verified executable or configuration.');
  }
  const local = { ...cleanEnv(env), SCCACHE_CONF: config };
  try {
    await exec.exec(binary, ['--show-stats'], { env: local });
    const stats = await status(exec, binary, local);
    // Read-only misses can count as write errors without a network write; only successful writes matter.
    if (!matchesMode(stats, mode) || (mode === 'READ_ONLY' && stats.stats.cache_writes !== 0)) {
      throw new Error('Compiler cache backend, effective mode, or write count was unexpected.');
    }
    core.info(`Compiler cache verified: ${mode}; ${stats.stats.cache_writes} writes`);
  } finally {
    await exec.exec(binary, ['--stop-server'], { env: local, ignoreReturnCode: true });
  }
}

module.exports = { start, report };
