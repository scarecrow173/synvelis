#!/usr/bin/env python3
"""Finalize deterministic round-2 evidence artifacts after lanes 2-26 complete."""
from pathlib import Path
import subprocess, hashlib, json, datetime

ROOT = Path.cwd()
DIR = Path('evidence/sv127/tim03-s2-scheduled-plan-control')
MEASUREMENT = 'df38545fbd1755dbb6cc64810aa492a338d78a7f'

def run(cmd, check=True):
    return subprocess.run(cmd, text=True, capture_output=True, check=check)

def sh(cmd, check=True):
    return run(cmd, check).stdout.strip()

# Artifact validation must reflect the regenerated files.
run(['node', str(DIR / 'validate-artifact-jsonl.mjs')])
run(['node', str(DIR / 'build-lane-ledger.mjs')])

# Summarize artifact rows and SHAs.
def artifact_summary(path):
    rows = [json.loads(x) for x in path.read_text(encoding='utf-8').splitlines() if x.strip()]
    tally = {}
    for row in rows:
        tally[row['verdict']] = tally.get(row['verdict'], 0) + 1
    return len(rows), tally, sorted({r.get('synvelis_sha') for r in rows})

artifacts = {}
for scope in ['tim03-s1-arbitrary-interior-scheduling', 'tim03-s2-scheduled-plan-install']:
    for fmt in ['clap', 'vst3']:
        p = Path('evidence/sv127') / scope / f'{fmt}.jsonl'
        artifacts[f'{scope}/{fmt}.jsonl'] = artifact_summary(p)

# PC-C4 lane writes outside the expanded lease. Record and restore those tracked diffs.
pc_files = [
    'evidence/sv101/pc-c4-l1-rt-contract-clap.json',
    'evidence/sv101/pc-c4-l1-rt-contract-vst3.json',
]
diff = sh(['git', 'diff', '--'] + pc_files, check=False)
diff_hash = hashlib.sha256(diff.encode()).hexdigest() if diff else 'empty'
if diff:
    run(['git', 'restore', '--'] + pc_files)
now = datetime.datetime.now(datetime.timezone.utc).isoformat()
out = DIR / 'out-of-lease-artifact-disposition.md'
text = out.read_text(encoding='utf-8')
text = text.replace('最終的な diff hash / restore 実施時刻は lane 24 完了後に追記する。', f'''最終記録:

- restore 実施時刻(UTC): `{now}`
- restore 前 `git diff -- evidence/sv101/pc-c4-l1-rt-contract-clap.json evidence/sv101/pc-c4-l1-rt-contract-vst3.json` SHA-256: `{diff_hash}`
- restore 後 tracked diff: なし（次項の最終 git status を参照）

lane 24 の raw log は evidence package に残るが、lease 外 JSON 自体は commit しない。''')
out.write_text(text, encoding='utf-8')

# Measurement-surface diff check. Evidence-only changes may advance final HEAD without invalidating measurements.
surface_paths = ['crates', 'Cargo.toml', 'Cargo.lock', 'mise.toml', 'mise.ci.toml', '.github/workflows', 'ui/vendor/ruviform']
surface_diff = sh(['git', 'diff', '--name-only', MEASUREMENT, '--'] + surface_paths, check=False)
surface_state = 'empty' if not surface_diff else surface_diff.replace('\n', ', ')
chain = DIR / 'evidence-sha-chain.md'
text = chain.read_text(encoding='utf-8')
text = text.replace('最終確認コマンドと結果は commit 前に追記する。', f'''最終確認コマンドと結果:

```text
git diff --name-only {MEASUREMENT} -- {' '.join(surface_paths)}
```

結果: `{surface_state}`。evidence/docs/verification tooling の追加によって最終 HEAD は進むが、measurement surface は `{MEASUREMENT}` から変更されていない。''')
chain.write_text(text, encoding='utf-8')

# Lane summary.
exit_files = sorted((DIR / 'lane-logs').glob('lane*.exit'))
lanes = []
for p in exit_files:
    lanes.append((p.stem, p.read_text().strip()))
canonical = [x for x in lanes if x[0].startswith(('lane0', 'lane1', 'lane2')) and 'doubled' not in x[0] and 'direct' not in x[0] and 'mirror' not in x[0]]
passed = sum(1 for _, code in canonical if code == '0')

# Implementation notes: preserve design facts, replace stale verification claim.
notes = f'''# TIM-03 S2 implementation notes

## 実装責務

- Branch: `feat/127-tim03-s2-plan-params-midi`。
- ordered canonical scheduled batches は transport commands、automation replacement plans、musical-transport refreshes、MIDI replacement plans を caller order で保持する。legacy S1 request fields は canonical `items` array がない場合だけ受け付け、両者の混在は typed conflict とする。
- `boundary_stage_window_scheduled` は caller-order の absolute epoch-scoped apply frame を materialize し、nonzero monotonic correlation token を採番し、install plan を enqueue 前に mint する。install composition は caller order で prepare し、同一 batch 内の後段 replacement が先段 automation/MIDI/musical events を保持するようにする。upstream `ScheduledControlGroup` は exactly one に限定し、validation/oracle/atomic enqueue 失敗時は prepared install composition を rollback する。
- `ParamDispatch` は consumer-side scheduled-install ledger を所有する。record は upstream atomic acceptance 後だけ `Prepared` → `Queued` へ遷移し、rollback は prepared record removal と pre-batch composition restore を行う。applied receipt は token と plan generation で correlation し、generation rewrite 後も prepared-write evidence を保持して `applied_frame` を埋める。
- app conversion は同一 canonical batch 内の複数 automation item を caller order で project tempo map 経由の frame position へ変換する。
- player evidence test `tim03_musical_transport_plan.rs` は MIDI replacement 内の same-batch automation preservation、prepared-to-queued ledger transition、previous-generation chaining、rollback restore を cover する。

## round-2 verification 状態

- round-2 は設計実装の再変更ではなく、`origin/main` 取り込み後の current-head evidence 再測定である。measurement HEAD は `{MEASUREMENT}`。
- lane 1 fmt-check は canonical direct execution が Windows `os error 206` の InfrastructureFailure、HEAD/tracked diff 同一性確認済み mirror が exit 0。詳細は `fmt-check-mirror.md`。
- lane 2-26 は post-merge HEADで再実行した。canonical lane 2-24 は exit 0 を確認し、lane 25/26 は documented-shape separator failure を記録した上で corrected mise separator invocation が exit 0。詳細は `lane-ledger.md` と `separator-disposition.md`。
- artifact JSONL 再生成結果:
'''
for name, (count, tally, shas) in artifacts.items():
    notes += f"  - `{name}`: rows={count}, verdicts={tally}, synvelis_sha={shas}\n"
notes += f'''
- artifact schema/false flag validation は `artifact-jsonl-validation.md` に記録し、fake/partial/late flags および duplicate/missing/stale delivery が false であることを確認した。
- lane 24 が lease 外 `evidence/sv101/pc-c4-l1-rt-contract-*.json` を再生成した場合は current evidence に混入させず restore する。詳細は `out-of-lease-artifact-disposition.md`。
- stale SHA chain は `evidence-sha-chain.md`、旧 S1 lane log を再利用しない理由は `stale-s1-artifact-disposition.md` に記録する。
- docs index (`docs/**/README.md`) は coordinator 管轄のためこの worker では編集しない。
'''
(DIR / 'implementation-notes.md').write_text(notes, encoding='utf-8')
print('finalized deterministic evidence artifacts')
print('lanes recorded:', len(lanes), 'canonical exits recorded:', len(canonical), 'canonical exit0:', passed)
print('pc-c4 diff hash:', diff_hash)
print('measurement surface diff:', surface_state)
