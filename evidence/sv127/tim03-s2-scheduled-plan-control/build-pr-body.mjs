import fs from 'node:fs';

const dir = 'evidence/sv127/tim03-s2-scheduled-plan-control';
const tsv = fs.readFileSync(`${dir}/lane-ledger.tsv`, 'utf8').trim().split(/\r?\n/);
const header = tsv[0].split('\t');
const rows = tsv.slice(1).map((line) => Object.fromEntries(line.split('\t').map((v, i) => [header[i], v])));
const laneRows = rows.filter((r) => /^\d+$/.test(r.lane));
const artifact = fs.existsSync(`${dir}/artifact-jsonl-validation.md`) ? fs.readFileSync(`${dir}/artifact-jsonl-validation.md`, 'utf8') : '';
const passCount = laneRows.filter((r) => r.verdict === 'Pass').length;
const failCount = laneRows.filter((r) => r.verdict === 'Fail').length;
const infraCount = laneRows.filter((r) => r.verdict === 'InfrastructureFailure').length;
const notRunCount = laneRows.filter((r) => r.verdict === 'NotRun').length;
const measurementHead = process.argv[2] || 'df38545fbd1755dbb6cc64810aa492a338d78a7f';
const finalHead = process.argv[3] || measurementHead;

const laneTable = [
  '| lane | verdict | exit | HEAD/log | 要点 |',
  '| --- | --- | --- | --- | --- |',
  ...laneRows.map((r) => `| ${r.lane} | ${r.verdict} | ${r.exit_code} | ${r.start_head === r.end_head ? r.start_head : `${r.start_head}→${r.end_head}`}; ${r.raw_log} | ${r.reason === '-' ? r.execution_shape : r.reason} |`),
].join('\n');

const acceptance = [
  '| acceptance | verdict | evidence / reason |',
  '| --- | --- | --- |',
  '| 1. consumer-owned PlanInstallLedger 分離 | Pass | player unit/integration lane 6 と S2 artifact lane 26。設計上の責務分離は round-1 re-gate で確認済み。 |',
  '| 2. 同一 batch 内 replacement 規則 | Pass | `same-due/two-plan-installs` row を含む lane 26 artifact。 |',
  '| 3. ScheduledControlBatch caller-order serialization | Pass with scoped Unsupported | same-due ordering/correlation rows は Pass。same-position param-events は independent distinct-value oracle がないため Unsupported のまま。 |',
  '| 4. typed rejection / conversion / validation gate | Pass | lane 6/7/25/26。S1 typed-negative matrix は fail row なし。 |',
  '| 5. due-aware dispatch と trace 責務 | Pass | lane 6、lane 23、lane 26。 |',
  '| 6. real ABI positive rows | Pass with documented Unsupported | lane 26 corrected mise shape。CLAP/VST3 各 77 rows。tiny-edge/upstream limitation row は Unsupported のまま。 |',
  '| 7. evidence schema / false flags | Pass | `artifact-jsonl-validation.md`。fake/partial/late flags と duplicate/missing/stale delivery は全 row false。 |',
  '| 8. tiny-edge / same-position unsupported | Pass | tiny-edge は rf#1206-lineage L1 PCM limitation、same-position param-events は independent distinct-value oracle 不在として Unsupported に留める。receipt/order evidence を Pass に昇格しない。 |',
  '| 9. 非回帰 | Pass | lane 2-24 が post-merge HEAD で exit 0。詳細は lane ledger。 |',
  '| 10. 日本語 docs / evidence | Pass | 本 PR body、`implementation-notes.md`、lane ledger、各 disposition。docs index は coordinator 管轄のため未編集。 |',
].join('\n');

const artifactLines = artifact.split(/\r?\n/).filter((line) => line.startsWith('- rows:') || line.startsWith('- verdicts:') || line.startsWith('- synvelis_sha:') || line.startsWith('- validation verdict:') || line.startsWith('## S'));
const artifactSummary = artifactLines.length ? artifactLines.join('\n') : 'artifact validation file を参照';

const body = `# TIM-03 S2 round-2 evidence update

## 概要

- measurement HEAD: \`${measurementHead}\`（\`origin/main\` \`a83479559b05b3596395ddcbbee404799eee709a\` 取り込み後）
- final/evidence HEAD: \`${finalHead}\`。measurement surface diff が空であることは \`evidence-sha-chain.md\` に記録。
- 対象: TIM-03 S2 scheduled plan install/control。S1/S2 real ABI JSONL を current post-merge HEAD で再生成。
- 27 lane 集計: Pass=${passCount}, Fail=${failCount}, InfrastructureFailure=${infraCount}, NotRun=${notRunCount}。timeout/inconclusive は Pass に数えていない。lane 1/25/26/27 の途中失敗 attempt は最終 verdict から消さず、exceptional dispositions と raw log に残す。
- この PR body は local verification の報告。required CI / merge 後 integration evidence は別扱いであり、local pass を CI pass と混同しない。

## acceptance 別結果（S2 scope）

${acceptance}

## artifact JSONL validation

${artifactSummary}

## lane-by-lane ledger（compact）

Full ledger: \`evidence/sv127/tim03-s2-scheduled-plan-control/lane-ledger.md\` / \`lane-ledger.tsv\`。raw log は \`lane-logs/\`。

${laneTable}

## review plane

- independent session-subagent review: NotRun。round-2 は worker による current-head evidence 再測定が主目的であり、独立レビューを実施しなかったことを隠さない。
- local verification と required CI / merge後 integration evidence は分離する。

## exceptional dispositions

- lane 1 fmt-check: canonical direct execution は Windows \`os error 206\` で InfrastructureFailure。HEAD/tracked diff 同一性を確認した short-path mirror が exit 0。製品 verdict は Pass、canonical failure は隠さず記録。詳細: \`fmt-check-mirror.md\`。
- lane 25/26 separator: documented-shape mise invocation は cargo へ test separator を渡せず InfrastructureFailure。同一 mise task の corrected separator invocation（\`-- -- --ignored ...\`）が artifact を再生成。direct cargo は canonical verdict に使わない。詳細: \`separator-disposition.md\`。
- stale artifacts: 旧 \`evidence/sv127/lane-logs\` は旧 worktree/SHA のもので current evidence に昇格しない。詳細: \`stale-s1-artifact-disposition.md\`。
- PC-C4 side effect: lane 24 は lease 外 \`evidence/sv101/pc-c4-l1-rt-contract-*.json\` を再生成するが、この PR には混入させず restore する。詳細: \`out-of-lease-artifact-disposition.md\`。
- lane 27 prek: 初回実行は \`.exit\` metadata 末尾 newline 欠落への end-of-file-fixer 修正で files-modified failure。newline 正規化と runner 修正後に再実行し、初回 log を保全。詳細: \`lane27-prek-disposition.md\`。
- SHA chain: \`44fcd7c9...\`（stale）→ \`c2e04a6f...\`（superseded）→ \`${measurementHead}\`（current measurement）。詳細: \`evidence-sha-chain.md\`。

## Unsupported / NotRun

- Unsupported は lane 25/26 artifact row として残り、Pass に昇格しない。S1 は 6 rows/format（tiny-edge/upstream limitation）、S2 は 23 rows/format（tiny-edge/upstream limitation 12、same-position param oracle limitation 11）。
- OS は Windows x86_64 の local OS-L1 evidence。macOS/Linux lane、GUI-L2/EXT-L3、3OS CI integration はこの PR の local verification では NotRun/別 evidence。required CI の結果を local pass として主張しない。
- docs index（\`docs/**/README.md\`）は coordinator が同期するため、この worker では編集していない。

## 実装メモ

\`evidence/sv127/tim03-s2-scheduled-plan-control/implementation-notes.md\` を参照。round-2 では設計実装の再変更ではなく、current-head canonical evidence の再測定・記録を行った。

## Test plan

- [x] post-merge measurement HEAD で lane 2-26 を実行し、raw log/exit code/SHA を採取
- [x] lane 25/26 artifact JSONL を再生成し、schema/false flags/row counts を validation
- [x] lane 1 fmt-check の os error 206 を mirror identity evidence と分離して記録
- [x] lane 25/26 separator mismatch を disposition として記録
- [x] lease 外 PC-C4 side effect を restore 対象として記録
- [x] lane 27 prek all-files を evidence freeze 後に実行
- [ ] required CI / merge 後 integration evidence（本 PR では未実施）
`;
fs.mkdirSync('target', { recursive: true });
fs.writeFileSync('target/pr-896-round2-body.md', body);
console.log('wrote target/pr-896-round2-body.md');
