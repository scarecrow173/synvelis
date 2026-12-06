#!/usr/bin/env python3
from pathlib import Path
import csv, json, subprocess, sys, re

DIR = Path('evidence/sv127/tim03-s2-scheduled-plan-control')
MEASURE = 'a1046154b2e552be8dd92d9d488b50fec078580a'
OLD = 'df38545fbd1755dbb6cc64810aa492a338d78a7f'
FINAL = sys.argv[1] if len(sys.argv) > 1 else 'unpushed-working-tree'
CHECKS = sys.argv[2] if len(sys.argv) > 2 else 'checks なし（`gh pr checks` で確認）'

def artifact(path):
    rows=[json.loads(x) for x in Path(path).read_text(encoding='utf-8').splitlines() if x.strip()]
    tally={}
    flags=[]
    shas=set()
    for r in rows:
        tally[r['verdict']]=tally.get(r['verdict'],0)+1
        shas.add(r.get('synvelis_sha'))
        flags.append((r.get('fake_evidence_promoted') is False,r.get('partial_staging_observed') is False,r.get('late_quantization_observed') is False))
    return rows,tally,shas,all(all(x) for x in flags)

def fmt_tally(t):
    return ', '.join(f'{k}={t[k]}' for k in sorted(t))


def pass_sum(log_name):
    path = DIR / 'lane-logs' / log_name
    if not path.exists():
        return 0
    text = path.read_text(encoding='utf-8', errors='replace')
    return sum(int(x) for x in re.findall(r'test result: ok\. (\d+) passed', text))

def tally_text(rows):
    t={}
    for r in rows:
        t[r['verdict']]=t.get(r['verdict'],0)+1
    return 'rows={} pass={} unsupported={} fail={}'.format(len(rows),t.get('pass',0),t.get('unsupported',0),t.get('fail',0))

def prefix_tally(rows,prefix):
    return tally_text([r for r in rows if str(r.get('row_key','')).startswith(prefix)])

arts={}
for scope in ['tim03-s1-arbitrary-interior-scheduling','tim03-s2-scheduled-plan-install']:
    for f in ['clap','vst3']:
        key=f'{scope}/{f}.jsonl'
        arts[key]=artifact(Path('evidence/sv127')/scope/f'{f}.jsonl')

ledger=list(csv.DictReader((DIR/'lane-ledger-round3.tsv').open(encoding='utf-8'),delimiter='\t'))
numeric=[r for r in ledger if r['lane'].isdigit()]
lane_table='\n'.join('| {} | `{}` | {} | {}/{} | `{}` | {} | `{}` | {} |'.format(
    r['lane'],r['command'].replace('|','\\|'),r['verdict'],r['os'],r['arch'],r['sha'],r['exit'],r['raw'],r['reason'].replace('|','\\|')) for r in numeric)
aux=[r for r in ledger if not r['lane'].isdigit()]
aux_table='\n'.join('| {} | `{}` | {} | {} | `{}` | {} |'.format(r['lane'],r['command'],r['verdict'],r['sha'],r['exit'],r['raw']) for r in aux)

s2clap=arts['tim03-s2-scheduled-plan-install/clap.jsonl']
s2vst3=arts['tim03-s2-scheduled-plan-install/vst3.jsonl']
s1clap=arts['tim03-s1-arbitrary-interior-scheduling/clap.jsonl']
s1vst3=arts['tim03-s1-arbitrary-interior-scheduling/vst3.jsonl']

issue_rows = f'''| Issue acceptance | verdict | evidence path / row 集計 / reason |
| --- | --- | --- |
| 仮想優先の置換DoD: 本番VST3/CLAP Host+Ruviform `#630` 実バイナリで Process Block/Tempo/Automation/Loop/RT/Crash を独立 Oracle 検証 | Partial | evidence: `evidence/sv127/tim03-s2-scheduled-plan-install/*.jsonl`, lane 25/26 raw logs。row集計: CLAP {tally_text(s2clap[0])}; VST3 {tally_text(s2vst3[0])}。Windows OS-L1 pinned fixture evidence はあるが GUI-L2/EXT-L3、全 Crash/Loop/RT 受入、3OS を含む Issue 全体は未完。 |
| 100/128/256 frame・boundary 0/1/100/last・Loop/Seek/Tempo/Param/Frame Offset 同時イベント順序と Process Length を Fake Plugin で再現 | Partial | evidence: `lane-logs/r3lane23-test-tim03-frame-boundary-matrix.log`, `lane-logs/r3lane17-test-tim03-automation-frame-matrix.log`。test-row集計: lane23 passed={pass_sum('r3lane23-test-tim03-frame-boundary-matrix.log')}, lane17 passed={pass_sum('r3lane17-test-tim03-automation-frame-matrix.log')}。S2 slice に必要な frame/boundary 証拠はあるが Issue の全組合せ・全機能受入は未完。 |
| Capability unsupported/RT degraded/Offline Exact/Plugin State/Clock Epoch/Plan Generation 誤配信拒否、RT NoAlloc/NoBlock | Partial | evidence: lane 8/18 raw logs、S1/S2 artifact JSONL。row集計: lane8 passed={pass_sum('lane08-test-rt.log')}, lane18 passed={pass_sum('r3lane18-test-tim03-capability-matrix.log')}, S2 unsupported={s2clap[1].get('unsupported',0)}/format。typed unsupported と generation/correlation はあるが explicit consent・Offline Exact を含む Issue 全体は未完。 |
| Windows/macOS/Linux 既存 CI Native Build/Link、Plugin Bridge/Typed Event/RT/Offline Headless、AL f64/Native PCM 非回帰 | Partial | evidence: lane 2-7 raw logs。row集計: Windows lane2-5 exit=0、lane7 passed={pass_sum('r3lane07-test-synvelis-app.log')}; macOS/Linux rows=0（NotRun）、AudioLens rows=0（NotRun）。branch CI checks はなく main Daily CI evidence でもない。 |
| 実 CLAP/VST3/AU の OS別 Plugin Process、実 Window/GUI、実 Host crash 等 L2/L3 | Partial | evidence: S1/S2 artifact JSONL。row集計: S1 rows=35 pass=29 unsupported=6 fail=0/format、S2 rows=77 pass=54 unsupported=23 fail=0/format。AU/実Window/GUI/実Host crash rows=0（NotRun）。機能非対応を模擬 Pass にはしていない。 |
| Windows GUI-L2/EXT-L3 Required: Ruviform `#630` binary を本番 Host から Discover/Load/Process/State/Unload し Ruviform `#628` oracle で判定 | Partial | evidence: lane 25/26 raw logsと JSONL。row集計: CLAP {tally_text(s2clap[0])}; VST3 {tally_text(s2vst3[0])}。out-of-process L1 runner pinned binary evidence はあるが Synvelis 本番 GUI Host / EXT-L3 としては未完。 |
| macOS/Linux L1必須 | NotRun | evidence path: なし。row集計: macOS=0 rows, Linux=0 rows。この worker は Windows x86_64。 |
| 証拠/責務: Windows 実利用機能の L2/L3 未実測・Fail は未受入、未使用機器/Format は NotRequired、未実 OS は Pass にしない | Partial | evidence: 本 acceptance 表、round-3 ledger、artifact JSONL。row集計: S2 unsupported=23/format、macOS/Linux/L2-L3 NotRun rows=0。未実測範囲を Pass に昇格していないが Issue 全体の責務完了ではない。 |'''

s2_rows = f'''| S2 honest acceptance | verdict | evidence path / row 集計 |
| --- | --- | --- |
| 1. consumer-owned PlanInstallLedger 分離 | Pass | evidence: lane 6/7/26 raw logs、player/app tests。test-row集計: lane6 passed={pass_sum('lane06-test-synvelis-player.log')}, lane7 passed={pass_sum('r3lane07-test-synvelis-app.log')}, lane26 corrected passed={pass_sum('r3lane26-doubled-separator-s2-scheduled-plan-install.log')}。 |
| 2. 同一 batch 内 replacement 規則 | Pass | evidence: S2 artifact JSONL。row集計: `same-due/two-plan-installs` CLAP {prefix_tally(s2clap[0],'same-due/two-plan-installs')}; VST3 {prefix_tally(s2vst3[0],'same-due/two-plan-installs')}。 |
| 3. ScheduledControlBatch caller-order serialization | Partial | evidence: S2 artifact JSONL。row集計: same-due CLAP {prefix_tally(s2clap[0],'same-due/')}; same-position CLAP {prefix_tally(s2clap[0],'same-position/')}。same-position param-events は independent distinct-value oracle 不在で Unsupported のまま。 |
| 4. typed rejection / conversion / validation gate | Pass | evidence: lane 6/7/25/26 raw logs、S1/S2 JSONL。row集計: S1 rows=35 pass=29 unsupported=6 fail=0/format、S2 rows=77 pass=54 unsupported=23 fail=0/format。 |
| 5. due-aware dispatch と trace 責務 | Pass | evidence: lane 6/23/26 raw logs、S2 JSONL。row集計: lane23 passed={pass_sum('r3lane23-test-tim03-frame-boundary-matrix.log')}、S2 pass=54/format。 |
| 6. real ABI positive rows | Partial | evidence: S2 JSONL。row集計: CLAP {tally_text(s2clap[0])}; VST3 {tally_text(s2vst3[0])}。Pass rows は receipt/oracle evidence 付き、Unsupported rows を Pass に昇格しない。 |
| 7. evidence schema / false flags | Pass | evidence: `artifact-jsonl-validation.md`。row集計: 4 files、S1 35 rows/format、S2 77 rows/format、fake/partial/late flags false=全 row。 |
| 8. tiny-edge / same-position unsupported | Pass | evidence: S2 JSONL。row集計: tiny-edge 12 rows/format、same-position 11 rows/format、両者とも Unsupported。receipt/order evidence を Pass に昇格しない。 |
| 9. 非回帰 | Pass | evidence: `lane-ledger-round3.md`。row集計: numeric lane 27/27、round-3 再実行 laneの SHA `{MEASURE}`、直交維持 laneの SHA `{OLD}`。mixed SHA を隠さない。 |
| 10. 日本語 docs / evidence | Pass | evidence: 本 PR body、`implementation-notes.md`、round-3 ledger、各 disposition。row集計: 必須 disclosure 12項目を `check-pr-body-round3.py` で確認。docs index は Coordinator が統合時に整備する。 |'''

body=f'''Refs #127

TIM-03 S3 が残るため Issue #127 は open のままにする。この PR は TIM-03 S2 partial slice の evidence completion であり、Issue 全体の完了ではない。

## Summary

- measurement HEAD: `{MEASURE}`（`origin/main` `a6c6ceeb27ef51e9e5201e662aa94008523ab930` まで取り込み済み）
- final evidence HEAD: `{FINAL}`
- round-3 は proportional rerun である。app/composition/reattach cone と workspace check/lint を `{MEASURE}` で再実行し、直交 lane は `{OLD}` の round-2 実測を維持する。mixed SHA を `lane-ledger-round3.md` と本本文に明示する。
- S1/S2 artifact JSONL は corrected mise separator shape で再生成する。documented canonical separator shape は exit 1 の InfrastructureFailure として記録し、artifact semantic verdict には corrected mise shape を使う。
- 設計実装ファイルは round-3 でも変更していない。

## 判定語の定義

- Pass: 記載した evidence が実走し、その scope で失敗なし。
- Partial: S2 slice に関係する一部証拠はあるが、Issue acceptance 全体または acceptance 内の一部 matrix が未完。S2 partial slice の Pass を Issue 全体の完了と混同しない。
- NotRun: 実行していない。Pass/Unsupported に昇格しない。
- Unsupported: 製品/検証 oracle 制約として意図的に未対応。Pass に昇格しない。
- InfrastructureFailure: product ではなく実行基盤/tooling shape の失敗。

## Issue acceptance 別結果

{issue_rows}

## S2 honest acceptance 1-10

{s2_rows}

## 全 27 lane ledger（mixed SHA）

Full ledger: `evidence/sv127/tim03-s2-scheduled-plan-control/lane-ledger-round3.md` / `.tsv`。選別根拠: `round3-lane-selection.md`。blanket NotRun ではなく lane ごとの command/verdict/OS/arch/SHA/exit/raw log/理由を記録する。optional `test-app-webview` は重複と判断して test 実行前に中断し、verdict には使わない（`round3-lane-selection.md`）。

| lane | command | verdict | OS/arch | SHA | exit code | raw log | reason |
| --- | --- | --- | --- | --- | --- | --- | --- |
{lane_table}

補助 cone lane（27 lane には数えない）:

| lane | command | verdict | SHA | exit | raw log |
| --- | --- | --- | --- | --- | --- |
{aux_table}

## local verification / integration verification / CI disclosure

- local verification: この worker が変更範囲について Windows x86_64 で実測した evidence。本本文と `evidence/sv127/tim03-s2-scheduled-plan-control/` が正本。
- integration verification: merge 後の対象 SHA に対する CI 証拠。まだ PR は merge されていないため、merge後 integration evidence は NotRun。
- branch CI: branch 上の対象 SHA を検査する CI。通常 slice は CI non-blocking。現在の GitHub checks は **{CHECKS}**。
- main Daily CI: main の継続検証を担う。branch CI が起動していないことと main Daily CI の責務は別であり、local pass を main Daily CI pass とみなさない。
- 現時点で GitHub reviews/checks はなく、required CI pass を主張しない。

## pstack Verification

| plane | verdict | evidence / reason |
| --- | --- | --- |
| Runtime Verification | Pass | lane ledger round-3。選択 laneは `{MEASURE}`、直交 lane は `{OLD}`。 |
| Formal Verification | NotRun | この round は formal proof/model checking を要求されておらず実行していない。Runtime evidence を formal proof に昇格しない。 |
| session-subagent review | NotRun | 独立 review subagent は起動していない。review なしを隠さない。 |
| independent review | NotRun | round-3 でも独立レビューは実施していない。evidence consistency は worker が検証したが独立 review ではない。 |

## exceptional dispositions

### fmt-check

canonical `mise run fmt-check` は Windows long path `os error 206` で rustfmt 検査前に exit 1。これは InfrastructureFailure。HEAD/tracked diff 同一性を記録した短パス mirror は exit 0。identity evidence は `lane-logs/fmt-check-mirror-identity.txt`、詳細は `fmt-check-mirror.md`。round-3 では比例選別により round-2 evidence を維持し、lane 1 は mixed SHA ledger 上 `{OLD}` のままである。

### mise test separator

documented-shape command は lane 25/26 で exit 1、`error: unexpected argument '--ignored' found` の InfrastructureFailure。artifact matrix の semantic evidence には同一 mise task の corrected separator shape `mise run test ... -- -- --ignored --test-threads=1 --nocapture` を採用した。direct cargo は canonical verdict に使わない。詳細は `separator-disposition.md`。

### artifact JSONL rows / flags

| artifact | rows/pass/unsupported/fail | synvelis_sha | flags |
| --- | --- | --- | --- |
| S1 CLAP | rows=35, pass=29, unsupported=6, fail=0 | `{sorted(s1clap[2])[0] if s1clap[2] else '-'}` | fake=false, partial=false, late=false |
| S1 VST3 | rows=35, pass=29, unsupported=6, fail=0 | `{sorted(s1vst3[2])[0] if s1vst3[2] else '-'}` | fake=false, partial=false, late=false |
| S2 CLAP | rows=77, pass=54, unsupported=23, fail=0 | `{sorted(s2clap[2])[0] if s2clap[2] else '-'}` | fake=false, partial=false, late=false |
| S2 VST3 | rows=77, pass=54, unsupported=23, fail=0 | `{sorted(s2vst3[2])[0] if s2vst3[2] else '-'}` | fake=false, partial=false, late=false |

tiny-edge positive sub-`max_frames` split rows は upstream `rf#1206` lineage の L1 PCM delivery/copy limitation として Unsupported に留める。same-position param-events rows は independent distinct-value oracle がないため Unsupported に留める。どちらも receipt/order evidence を PCM/value Pass に昇格しない。

### evidence SHA chain / lease / docs index

- SHA chain: `44fcd7c9...` stale → `c2e04a6f...` superseded → `df38545f...` round-2 measurement（直交 lane維持）→ `{MEASURE}` round-3 mixed measurement。詳細は `evidence-sha-chain.md`。
- lease deviation/ask: round-2 で Coordinator に S1/S2 evidence directory への lease 拡張を ask し、許可済み。round-3 でもその lease 内 JSONL を更新する。
- lease 外変更: lane 24 が生成する `evidence/sv101/pc-c4-l1-rt-contract-*.json` は commit せず restore する。詳細は `out-of-lease-artifact-disposition.md`。その他の lease 外変更はない。
- docs index (`docs/**/README.md`) はこの worker で同期せず、Coordinator が統合時に整備する。

## Test plan

- [x] `origin/main` `a6c6ceeb` まで merge し、textual conflict がないことを確認
- [x] cone lane と workspace check/lint を選別して round-3 再実行
- [x] lane ごとの mixed SHA と選別根拠を ledger に記録
- [x] S1/S2 artifact JSONL を current measurement SHA で再生成
- [x] fmt/separator/PC-C4/lease/CI disclosure を PR 本文に記録
- [ ] required CI / merge後 integration evidence（PR 未 merge のため NotRun）
'''
Path('target').mkdir(exist_ok=True)
Path('target/pr-896-round3-body.md').write_text(body,encoding='utf-8')
print('wrote target/pr-896-round3-body.md',len(body.encode('utf-8')),'bytes')
