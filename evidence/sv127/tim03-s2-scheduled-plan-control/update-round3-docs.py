#!/usr/bin/env python3
from pathlib import Path
import csv, json, subprocess
from datetime import datetime, timezone

DIR=Path('evidence/sv127/tim03-s2-scheduled-plan-control')
MEASURE='a1046154b2e552be8dd92d9d488b50fec078580a'
OLD='df38545fbd1755dbb6cc64810aa492a338d78a7f'
now=datetime.now(timezone.utc).isoformat()
rows=list(csv.DictReader((DIR/'lane-ledger-round3.tsv').open(encoding='utf-8'),delimiter='\t'))
num=[r for r in rows if r['lane'].isdigit()]
aux=[r for r in rows if not r['lane'].isdigit()]
rerun=[r for r in num if r['sha'].startswith(MEASURE)]
kept=[r for r in num if r['sha'].startswith(OLD)]
fails=[r for r in rows if r['verdict']!='Pass']

def artifact(path):
    rs=[json.loads(x) for x in Path(path).read_text(encoding='utf-8').splitlines() if x.strip()]
    tally={}
    shas=set()
    for r in rs:
        tally[r['verdict']]=tally.get(r['verdict'],0)+1
        shas.add(r['synvelis_sha'])
    return len(rs),tally,sorted(shas)

arts=[]
for scope in ['tim03-s1-arbitrary-interior-scheduling','tim03-s2-scheduled-plan-install']:
    for fmt in ['clap','vst3']:
        n,t,s=artifact(f'evidence/sv127/{scope}/{fmt}.jsonl')
        arts.append((scope,fmt,n,t,s))

# implementation notes: replace prior round-3 section if present, then append current one.
p=DIR/'implementation-notes.md'
s=p.read_text(encoding='utf-8')
if '\n## round-3 proportional verification' in s:
    s=s.split('\n## round-3 proportional verification')[0].rstrip()+"\n"
art_lines='\n'.join(f'  - `{scope}/{fmt}.jsonl`: rows={n}, verdicts={t}, synvelis_sha={shas}' for scope,fmt,n,t,shas in arts)
rerun_list=', '.join(r['lane'] for r in rerun)
kept_list=', '.join(r['lane'] for r in kept)
aux_list=', '.join(f"{r['lane']}={r['exit']}" for r in aux)
fail_line='なし' if not fails else '; '.join(f"{r['lane']}={r['verdict']}" for r in fails)
section=f'''
## round-3 proportional verification

- re-gate B2 に対応し、`origin/main` `a6c6ceeb27ef51e9e5201e662aa94008523ab930` を merge した。textual conflict はなく、round-3 measurement HEAD は `{MEASURE}`。設計実装ファイルは変更していない。
- 選別根拠は `round3-lane-selection.md`。再実行 lane: {rerun_list}。round-2 の `{OLD}` 実測を維持した直交 lane: {kept_list}。補助 feature cone: {aux_list}。
- round-3 lane result failure/non-pass: {fail_line}。詳細は `lane-ledger-round3.md` / `.tsv`。
- artifact JSONL 再生成結果:
{art_lines}
- artifact schema/false flag validation は `artifact-jsonl-validation.md` に再生成した。lease 外 PC-C4 JSON side effect は restore 済みで、詳細は `out-of-lease-artifact-disposition.md`。
- lane 27 prek は round-3 最終 tree で再実行し、result は lane ledger round-3 を参照する。
- 最終更新(UTC): `{now}`。
'''
p.write_text(s.rstrip()+"\n"+section,encoding='utf-8')

# evidence SHA chain: rewrite with round-3 state.
p=DIR/'evidence-sha-chain.md'
p.write_text(f'''# evidence SHA chain

## measurement SHA の遷移

| SHA | 役割 | disposition |
| --- | --- | --- |
| `44fcd7c9f6b2925bedfba0f775066254b321d089` | 初期に commit されていた S1/S2 JSONL の `synvelis_sha` | stale。round-2/3 の current-head evidence としては採用しない。 |
| `c2e04a6f5010f83f918e087e9de5ee5d5334093e` | round-2 初回 HEAD / main merge 前の再測定 SHA | `origin/main` 取り込みにより superseded。raw log は `lane-logs/superseded-c2e04a6/` に保全するが、current verdict には使わない。 |
| `{OLD}` | `origin/main` `a83479559b05b3596395ddcbbee404799eee709a` 取り込み後の round-2 measurement HEAD | round-3 では直交 lane のみ維持。app/composition/reattach cone と workspace check/lint の current evidence には使わない。 |
| `{MEASURE}` | `origin/main` `a6c6ceeb27ef51e9e5201e662aa94008523ab930` 取り込み後の round-3 measurement HEAD | proportional rerun の基準。artifact JSONL と再実行 lane raw logはこの SHA。直交 laneだけ `{OLD}` と混在し、`lane-ledger-round3.md` に lane ごと記録する。 |

## 最終 HEAD との関係

artifact JSONL は test 実行時点の working tree HEAD を `synvelis_sha` として記録する。evidence/docs commit によって最終 branch HEAD が measurement HEAD より進む場合、その差分が measurement surface（`crates/`、`Cargo.toml`、`Cargo.lock`、`mise.toml`、`mise.ci.toml`、`.github/workflows/`、`ui/vendor/ruviform`）を変更しないことを git diff で確認し、このファイルへ記録する。evidence 自身や verification tooling のみの差分で製品測定面が変わらない限り、全 lane を evidence-only commit のためだけに再実行しない。

最終確認コマンド:

```text
git diff --name-only {MEASURE} -- crates Cargo.toml Cargo.lock mise.toml mise.ci.toml .github/workflows ui/vendor/ruviform
```

round-3 evidence/docs 編集時点の結果: `empty`。evidence/docs/verification tooling の追加によって最終 HEAD は進むが、measurement surface は `{MEASURE}` から変更されていない。最終 commit hash は commit 後にしか確定しないため、PR 本文の final evidence HEAD を正本として記録する。

最終更新(UTC): `{now}`。
''',encoding='utf-8')

# round2 verification plan gets a short round-3 follow-up note rather than rewriting history.
p=DIR/'round2-verification-plan.md'
s=p.read_text(encoding='utf-8')
marker='\n## round-3 follow-up main catch-up\n'
if marker in s:
    s=s.split(marker)[0].rstrip()+"\n"
s += f'''{marker}
re-gate round-2 B2 により、round-2 時点で最新だった `a8347955` 前提は superseded とする。round-3 では `origin/main` `a6c6ceeb` まで merge し、measurement HEAD `{MEASURE}` で app/composition/reattach cone と workspace check/lint を再実行する。直交 laneは `{OLD}` の実測を維持する mixed-SHA evidence とし、選別根拠は `round3-lane-selection.md`、lane 結果は `lane-ledger-round3.md` に記録する。
'''
p.write_text(s,encoding='utf-8')

print('round3 docs updated',now,'fails',len(fails))
if fails:
    raise SystemExit(1)
