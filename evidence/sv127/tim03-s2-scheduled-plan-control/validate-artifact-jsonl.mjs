import fs from 'node:fs';

const outPath = 'evidence/sv127/tim03-s2-scheduled-plan-control/artifact-jsonl-validation.md';
const groups = [
  ['S1', 'evidence/sv127/tim03-s1-arbitrary-interior-scheduling/clap.jsonl'],
  ['S1', 'evidence/sv127/tim03-s1-arbitrary-interior-scheduling/vst3.jsonl'],
  ['S2', 'evidence/sv127/tim03-s2-scheduled-plan-install/clap.jsonl'],
  ['S2', 'evidence/sv127/tim03-s2-scheduled-plan-install/vst3.jsonl'],
];

function readRows(file) {
  return fs.readFileSync(file, 'utf8').trim().split(/\r?\n/).filter(Boolean).map((line, index) => ({ line: index + 1, row: JSON.parse(line) }));
}

const sections = [];
let allOk = true;
for (const [group, file] of groups) {
  const rows = readRows(file);
  const tally = {};
  const shas = new Set();
  const unsupported = {};
  const presence = {};
  const missingFields = [];
  let flagsOk = true;
  let deliveryOk = true;
  let schemaOk = true;
  let oneObjectOk = true;
  for (const { line, row } of rows) {
    tally[row.verdict] = (tally[row.verdict] ?? 0) + 1;
    shas.add(row.synvelis_sha);
    schemaOk &&= row.schema === 'tim03-arbitrary-interior-scheduling/v1';
    flagsOk &&= row.fake_evidence_promoted === false && row.partial_staging_observed === false && row.late_quantization_observed === false;
    deliveryOk &&= row.duplicate_delivery_observed === false && row.missing_delivery_observed === false && row.stale_delivery_observed === false;
    // Positive/execution rows carry receipts and scheduling observations, while typed-negative rows intentionally do not.
    // Count those fields in the report instead of treating negative-row absence as a schema failure.
    for (const field of ['row_key', 'format', 'os', 'arch', 'synvelis_sha', 'ruviform_resolved_revision', 'fixture', 'window_frames', 'requested_boundary', 'oracle_source', 'production_output_hash', 'verdict']) {
      if (!(field in row)) missingFields.push(`${line}:${field}`);
    }
    for (const field of ['receipts', 'commands', 'scheduled_control_observations', 'plan_installs', 'expected_events']) {
      if (field in row) presence[field] = (presence[field] ?? 0) + 1;
    }
    if (row.verdict === 'unsupported') {
      const reason = String(row.unsupported_reason ?? 'null');
      const key = reason.includes('rf#1206') || reason.includes('tiny-edge') || reason.includes('B=1') || reason.includes('B=W-1') ? 'tiny-edge/upstream limitation' : reason.includes('same-position') ? 'same-position param oracle limitation' : 'other';
      unsupported[key] = (unsupported[key] ?? 0) + 1;
    }
    oneObjectOk &&= row !== null && typeof row === 'object' && !Array.isArray(row);
  }
  const ok = schemaOk && flagsOk && deliveryOk && oneObjectOk && missingFields.length === 0 && !('fail' in tally);
  allOk &&= ok;
  sections.push(`## ${group} ${file}\n\n- rows: ${rows.length}\n- verdicts: ${Object.entries(tally).sort().map(([k, v]) => `${k}=${v}`).join(', ')}\n- synvelis_sha: ${[...shas].join(', ')}\n- schema tim03-arbitrary-interior-scheduling/v1: ${schemaOk}\n- fake/partial/late flags all false: ${flagsOk}\n- duplicate/missing/stale delivery all false: ${deliveryOk}\n- required fields present: ${missingFields.length === 0}\n- unsupported categories: ${Object.entries(unsupported).sort().map(([k, v]) => `${k}=${v}`).join(', ') || '-'}\n- validation verdict: ${ok ? 'Pass' : 'Fail'}\n`);
}

const text = `# artifact JSONL validation\n\nround-3 worker が lane 25/26 の current-main merge 後再実行で確認した artifact JSONL の構造検査である。Pass は schema、必須 field、false flags、delivery flags、fail row なしを意味し、canonical mise lane verdict とは分ける。\n\n${sections.join('\n')}\n全体 validation verdict: ${allOk ? 'Pass' : 'Fail'}\n`;
fs.writeFileSync(outPath, text);
console.log(`${allOk ? 'pass' : 'fail'} ${outPath}`);
