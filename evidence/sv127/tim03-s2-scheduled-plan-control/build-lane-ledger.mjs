import fs from 'node:fs';
import path from 'node:path';

const root = process.cwd();
const evidenceDir = 'evidence/sv127/tim03-s2-scheduled-plan-control';
const logDir = path.join(evidenceDir, 'lane-logs');

const lanes = [
  [1, 'lane01-fmt-check', 'mise run fmt-check', 'Rust formatting 非回帰'],
  [2, 'lane02-check-synvelis-player', 'mise run check synvelis-player', 'player crate 型チェック'],
  [3, 'lane03-check-synvelis-app', 'mise run check synvelis-app', 'app crate 型チェック'],
  [4, 'lane04-lint-synvelis-player', 'mise run lint synvelis-player', 'player crate lint -D warnings'],
  [5, 'lane05-lint-synvelis-app', 'mise run lint synvelis-app', 'app crate lint -D warnings'],
  [6, 'lane06-test-synvelis-player', 'mise run test synvelis-player', 'player unit/integration 非回帰'],
  [7, 'lane07-test-synvelis-app', 'mise run test synvelis-app', 'app unit/integration 非回帰'],
  [8, 'lane08-test-rt', 'mise run test-rt', 'RT NoAlloc/NoBlock 非回帰'],
  [9, 'lane09-test-msrv', 'mise run test-msrv', 'declared MSRV compile/test 非回帰'],
  [10, 'lane10-check-headless-deps', 'mise run check-headless-deps', 'headless dependency tree 非回帰'],
  [11, 'lane11-check-ruviform-rev', 'mise run check-ruviform-rev', 'ruviform pin/vendor 整合'],
  [12, 'lane12-build-runner', 'mise run build synvelis-plugin-test-l1-runner', 'artifact-dependent L1 runner 事前 build'],
  [13, 'lane13-test-tim03-l1', 'mise run test-tim03-l1', '既存 L1 process oracle 非回帰'],
  [14, 'lane14-test-tim03-transport', 'mise run test-tim03-transport', 'transport application 非回帰'],
  [15, 'lane15-test-tim03-stateful-boundary', 'mise run test-tim03-stateful-boundary', 'stateful boundary 非回帰'],
  [16, 'lane16-test-tim03-fault-isolation', 'mise run test-tim03-fault-isolation', 'fault isolation 非回帰'],
  [17, 'lane17-test-tim03-automation-frame-matrix', 'mise run test-tim03-automation-frame-matrix', 'automation frame matrix 非回帰'],
  [18, 'lane18-test-tim03-capability-matrix', 'mise run test-tim03-capability-matrix', 'capability matrix 非回帰'],
  [19, 'lane19-test-tim03-loop-automation-coexistence', 'mise run test-tim03-loop-automation-coexistence', 'loop/automation coexistence 非回帰'],
  [20, 'lane20-test-tim03-instrument-transport', 'mise run test-tim03-instrument-transport', 'instrument transport oracle 非回帰'],
  [21, 'lane21-test-tim03-production-transport', 'mise run test-tim03-production-transport', 'production musical transport 非回帰'],
  [22, 'lane22-test-tim03-dynamic-musical-transport', 'mise run test-tim03-dynamic-musical-transport', 'dynamic musical transport 非回帰'],
  [23, 'lane23-test-tim03-frame-boundary-matrix', 'mise run test-tim03-frame-boundary-matrix', 'frame/boundary matrix 非回帰'],
  [24, 'lane24-test-pc-c4-l1', 'mise run test-pc-c4-l1', 'PC-C4 real ABI binding 非回帰'],
  [25, 'lane25-canonical-s1-arbitrary', 'mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture', 'S1 real ABI/negative matrix 非回帰'],
  [26, 'lane26-canonical-s2-scheduled-plan-install', 'mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- --ignored --test-threads=1 --nocapture', 'S2 real ABI positive matrix'],
  [27, 'lane27-prek-all-files', 'mise exec -- prek run --all-files', 'pre-commit hooks all-files'],
];

function exists(file) {
  return fs.existsSync(path.join(root, file));
}

function read(file) {
  return fs.readFileSync(path.join(root, file), 'utf8');
}

function parseMeta(base) {
  const metaPath = path.join(logDir, `${base}.meta`);
  if (!fs.existsSync(metaPath)) return null;
  const out = {};
  for (const line of fs.readFileSync(metaPath, 'utf8').split(/\r?\n/)) {
    const idx = line.indexOf('=');
    if (idx > 0) out[line.slice(0, idx)] = line.slice(idx + 1);
  }
  return out;
}

function firstFailure(log) {
  const lines = log.split(/\r?\n/);
  const patterns = [
    /os error 206/i,
    /unexpected argument/i,
    /^error(\[|:)/i,
    /error: /i,
    /FAILED/,
    /failures:/i,
    /task failed/i,
    /panicked at/i,
    /assertion .* failed/i,
  ];
  for (const pattern of patterns) {
    const hit = lines.find((line) => pattern.test(line) && !line.includes('0 failed'));
    if (hit) return hit.trim().replace(/\|/g, '\\|').slice(0, 240);
  }
  const tail = lines.filter(Boolean).slice(-8).join(' / ').replace(/\|/g, '\\|');
  return tail.slice(0, 240) || 'raw log を参照';
}

function statusSummary(log) {
  const match = log.match(/start_status_begin\n([\s\S]*?)\nstart_status_end/);
  if (!match) return 'not recorded';
  const lines = match[1].split(/\r?\n/).filter(Boolean);
  const branch = lines[0] ?? '';
  const changes = lines.slice(1);
  if (changes.length === 0) return `${branch}; clean`;
  const evidenceOnly = changes.every((line) => line.includes('evidence/sv127/'));
  return `${branch}; ${changes.length} entries${evidenceOnly ? ' (evidence only)' : ''}`;
}

function jsonlSummary(file) {
  if (!exists(file)) return null;
  const rows = read(file).trim().split(/\r?\n/).filter(Boolean).map((line) => JSON.parse(line));
  const tally = {};
  let flagsOk = true;
  let deliveryOk = true;
  let schemaOk = true;
  const shas = new Set();
  for (const row of rows) {
    tally[row.verdict] = (tally[row.verdict] ?? 0) + 1;
    flagsOk &&= row.fake_evidence_promoted === false && row.partial_staging_observed === false && row.late_quantization_observed === false;
    deliveryOk &&= row.duplicate_delivery_observed === false && row.missing_delivery_observed === false && row.stale_delivery_observed === false;
    schemaOk &&= row.schema === 'tim03-arbitrary-interior-scheduling/v1';
    shas.add(row.synvelis_sha);
  }
  return { rows: rows.length, tally, flagsOk, deliveryOk, schemaOk, shas: [...shas] };
}

function artifactSummary(kind) {
  const files = kind === 's1'
    ? ['evidence/sv127/tim03-s1-arbitrary-interior-scheduling/clap.jsonl', 'evidence/sv127/tim03-s1-arbitrary-interior-scheduling/vst3.jsonl']
    : kind === 's2'
      ? ['evidence/sv127/tim03-s2-scheduled-plan-install/clap.jsonl', 'evidence/sv127/tim03-s2-scheduled-plan-install/vst3.jsonl']
      : [];
  if (!files.length) return '-';
  const parts = [];
  for (const file of files) {
    const format = path.basename(file, '.jsonl');
    const summary = jsonlSummary(file);
    if (!summary) {
      parts.push(`${format}: missing`);
      continue;
    }
    const tally = Object.entries(summary.tally).sort().map(([key, value]) => `${key}=${value}`).join(',');
    parts.push(`${format}: rows=${summary.rows} ${tally} sha=${summary.shas.join('/')} schema=${summary.schemaOk} falseflags=${summary.flagsOk} delivery=${summary.deliveryOk}`);
  }
  return parts.join('<br>');
}

function logFor(base) {
  const file = path.join(logDir, `${base}.log`);
  return fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : '';
}

function laneExecution(base) {
  const meta = parseMeta(base);
  const log = logFor(base);
  const exitFile = path.join(logDir, `${base}.exit`);
  if (!meta && !log) return null;
  const exit = fs.existsSync(exitFile) ? fs.readFileSync(exitFile, 'utf8').trim() : 'missing';
  return {
    meta,
    log,
    exit,
    firstFailure: exit === '0' ? '-' : firstFailure(log),
    status: statusSummary(log),
  };
}

function verdictFor(laneNo, base, execution) {
  if (!execution) return 'NotRun';
  if (execution.exit !== '0') {
    if (laneNo === 1 && execution.log.includes('os error 206')) return 'InfrastructureFailure';
    if ((laneNo === 25 || laneNo === 26) && execution.log.includes('unexpected argument')) return 'InfrastructureFailure';
    return 'Fail';
  }
  return 'Pass';
}

const auxBases = [
  ['lane01-fmt-check-mirror', 'fmt-check mirror', 'canonical direct が os error 206 のため、同一性確認済み短パス mirror で実行'],
  ['lane27-first-eof-fixer', 'lane 27 first prek attempt', 'end-of-file-fixer による .exit metadata 正規化で files-modified failure となった初回実行'],
  ['lane27-second-eof-fixer', 'lane 27 second prek attempt', '初回 lane27 .exit 自身の newline 正規化で files-modified failure となった 2 回目実行'],
  ['lane25-doubled-separator-s1-arbitrary', 'lane 25 doubled-separator mise', 'separator disposition の semantic artifact execution'],
  ['lane25-direct-cargo-s1-arbitrary', 'lane 25 direct cargo fallback', '補助証拠（canonical = mise）'],
  ['lane26-doubled-separator-s2-scheduled-plan-install', 'lane 26 doubled-separator mise', 'separator disposition の semantic artifact execution'],
  ['lane26-direct-cargo-s2-scheduled-plan-install', 'lane 26 direct cargo fallback', '補助証拠（canonical = mise）'],
];

const rows = [];
for (const [no, base, command, purpose] of lanes) {
  const execution = laneExecution(base);
  let verdict = verdictFor(no, base, execution);
  let shape = 'canonical';
  let rawLog = `lane-logs/${base}.log`;
  let exit = execution?.exit ?? '-';
  let reason = execution?.firstFailure ?? 'not executed';
  let startHead = execution?.meta?.start_head ?? '-';
  let endHead = execution?.meta?.end_head ?? '-';
  let os = execution?.meta?.os ?? '-';
  let arch = execution?.meta?.arch ?? '-';
  let status = execution?.status ?? '-';

  if (no === 1) {
    const mirror = laneExecution('lane01-fmt-check-mirror');
    if (execution?.exit !== '0' && mirror?.exit === '0') {
      verdict = 'Pass';
      shape = 'approved short-path mirror; canonical direct attempt recorded separately';
      rawLog = `lane-logs/${base}.log; lane-logs/lane01-fmt-check-mirror.log`;
      exit = `${execution.exit} canonical / ${mirror.exit} mirror`;
      reason = 'canonical direct は os error 206 の InfrastructureFailure。HEAD/tracked diff 同一性を確認した mirror が exit 0';
      startHead = execution.meta?.start_head ?? '-';
      endHead = mirror.meta?.end_head ?? execution.meta?.end_head ?? '-';
    }
  }

  if (no === 25 || no === 26) {
    const doubledBase = no === 25 ? 'lane25-doubled-separator-s1-arbitrary' : 'lane26-doubled-separator-s2-scheduled-plan-install';
    const doubled = laneExecution(doubledBase);
    if (execution?.exit !== '0' && execution?.log.includes('unexpected argument') && doubled?.exit === '0') {
      verdict = 'Pass';
      shape = 'corrected mise separator invocation; documented command attempt recorded separately';
      rawLog = `lane-logs/${base}.log; lane-logs/${doubledBase}.log`;
      exit = `${execution.exit} documented-shape / ${doubled.exit} corrected-shape`;
      reason = 'documented-shape mise invocation は cargo へ `--` separator を渡せず InfrastructureFailure。同一 mise task の corrected separator invocation が exit 0 で artifact を再生成';
      startHead = execution.meta?.start_head ?? '-';
      endHead = doubled.meta?.end_head ?? execution.meta?.end_head ?? '-';
    }
  }

  rows.push({
    no,
    command,
    purpose,
    shape,
    os,
    arch,
    startHead,
    endHead,
    status,
    exit,
    verdict,
    reason: verdict === 'Pass' && ![1, 25, 26].includes(no) ? '-' : reason,
    rawLog: execution ? rawLog : '-',
    artifacts: no === 25 ? artifactSummary('s1') : no === 26 ? artifactSummary('s2') : '-',
    evidenceKind: no === 27 ? '補助証拠（canonical = mise）' : 'canonical',
  });
}

for (const [base, label, note] of auxBases) {
  const execution = laneExecution(base);
  if (!execution) continue;
  const lane27FailureReason = base === 'lane27-first-eof-fixer'
    ? 'end-of-file-fixer が 58 個の .exit metadata に末尾 newline を追加した files-modified failure'
    : base === 'lane27-second-eof-fixer'
      ? '初回 lane27 .exit metadata 自身の末尾 newline 正規化による files-modified failure'
      : null;
  rows.push({
    no: 'aux',
    command: execution.log.match(/execution_command:(.*)/)?.[1]?.trim() ?? label,
    purpose: `${label}: ${note}`,
    shape: label,
    os: execution.meta?.os ?? '-',
    arch: execution.meta?.arch ?? '-',
    startHead: execution.meta?.start_head ?? '-',
    endHead: execution.meta?.end_head ?? '-',
    status: execution.status,
    exit: execution.exit,
    verdict: execution.exit === '0' ? 'Pass' : 'Fail',
    reason: execution.exit === '0' ? '-' : (lane27FailureReason ?? execution.firstFailure),
    rawLog: `lane-logs/${base}.log`,
    artifacts: base.includes('s1-') ? artifactSummary('s1') : base.includes('s2-') ? artifactSummary('s2') : '-',
    evidenceKind: base.includes('direct-cargo') ? '補助証拠（canonical = mise）' : 'canonical-equivalent candidate; disposition参照',
  });
}

function esc(value) {
  return String(value).replace(/\|/g, '\\|').replace(/\n/g, '<br>');
}

const header = '| lane | canonical command | execution shape | OS | arch | start HEAD | end HEAD | worktree status | exit code | verdict | reason / first failure | raw log | artifact rows | evidence kind |\n| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |';
const body = rows.map((row) => `| ${row.no} | \`${esc(row.command)}\` | ${esc(row.shape)} | ${esc(row.os)} | ${esc(row.arch)} | \`${esc(row.startHead)}\` | \`${esc(row.endHead)}\` | ${esc(row.status)} | ${esc(row.exit)} | ${row.verdict} | ${esc(row.reason)} | ${esc(row.rawLog)} | ${esc(row.artifacts)} | ${esc(row.evidenceKind)} |`).join('\n');

const md = `# TIM-03 S2 round-2 lane ledger\n\nこの ledger は round-2 worker が実行した 27 lane と補助 execution shape を記録する。 verdict は Pass/Fail/NotRun/Unsupported/InfrastructureFailure のいずれかであり、timeout/inconclusive を Pass や coverage に数えない。 lane 1 は canonical direct attempt の InfrastructureFailure と、同一性確認済み mirror の Pass を分けて記録する。 lane 25/26 は canonical mise shape と artifact matrix semantic execution を分けて解釈すること。\n\n${header}\n${body}\n`;
fs.writeFileSync(path.join(root, evidenceDir, 'lane-ledger.md'), md);

const tsvHeader = ['lane', 'canonical_command', 'execution_shape', 'os', 'arch', 'start_head', 'end_head', 'exit_code', 'verdict', 'reason', 'raw_log', 'artifact_rows', 'evidence_kind'];
const tsv = [tsvHeader.join('\t'), ...rows.map((row) => [row.no, row.command, row.shape, row.os, row.arch, row.startHead, row.endHead, row.exit, row.verdict, row.reason, row.rawLog, row.artifacts, row.evidenceKind].map((value) => String(value).replace(/\t/g, ' ').replace(/\r?\n/g, ' ')).join('\t'))].join('\n') + '\n';
fs.writeFileSync(path.join(root, evidenceDir, 'lane-ledger.tsv'), tsv);

console.log(`wrote ${rows.length} ledger rows`);
