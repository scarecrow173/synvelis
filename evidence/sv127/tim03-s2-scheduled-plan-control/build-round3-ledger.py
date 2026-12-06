#!/usr/bin/env python3
from pathlib import Path
import csv

DIR = Path('evidence/sv127/tim03-s2-scheduled-plan-control')
LOG = DIR / 'lane-logs'
MEASURE = 'a1046154b2e552be8dd92d9d488b50fec078580a'
OLD = 'df38545fbd1755dbb6cc64810aa492a338d78a7f'

lanes = [
(1,'lane01-fmt-check','mise run fmt-check','fmt/check lint ではなく比例選別で round-2 mirror evidence を維持'),
(2,'lane02-check-synvelis-player','mise run check synvelis-player','workspace compile-level interference 確認のため再実行'),
(3,'lane03-check-synvelis-app','mise run check synvelis-app','app/composition cone のため再実行'),
(4,'lane04-lint-synvelis-player','mise run lint synvelis-player','workspace lint-level interference 確認のため再実行'),
(5,'lane05-lint-synvelis-app','mise run lint synvelis-app','app/composition cone のため再実行'),
(6,'lane06-test-synvelis-player','mise run test synvelis-player','player内部 unit は main delta と直交。df38545f 実測維持'),
(7,'lane07-test-synvelis-app','mise run test synvelis-app','tim04 reattach / webview composition を含むため再実行'),
(8,'lane08-test-rt','mise run test-rt','RT内部は main delta と直交。df38545f 実測維持'),
(9,'lane09-test-msrv','mise run test-msrv','MSRV/dependency surface は今回の app delta と直交。df38545f 実測維持'),
(10,'lane10-check-headless-deps','mise run check-headless-deps','dependency tree は今回の app delta と直交。df38545f 実測維持'),
(11,'lane11-check-ruviform-rev','mise run check-ruviform-rev','ruviform rev は不変。df38545f 実測維持'),
(12,'lane12-build-runner','mise run build synvelis-plugin-test-l1-runner','artifact lane の runner を current SHA で再 build'),
(13,'lane13-test-tim03-l1','mise run test-tim03-l1','composition/activation baseline integration のため再実行'),
(14,'lane14-test-tim03-transport','mise run test-tim03-transport','transport application integration のため再実行'),
(15,'lane15-test-tim03-stateful-boundary','mise run test-tim03-stateful-boundary','production composition/activation seam を直接使うため conservative に再実行'),
(16,'lane16-test-tim03-fault-isolation','mise run test-tim03-fault-isolation','production composition/activation seam を直接使うため conservative に再実行'),
(17,'lane17-test-tim03-automation-frame-matrix','mise run test-tim03-automation-frame-matrix','production composition/activation seam を直接使うため conservative に再実行'),
(18,'lane18-test-tim03-capability-matrix','mise run test-tim03-capability-matrix','production composition/activation seam を直接使うため conservative に再実行'),
(19,'lane19-test-tim03-loop-automation-coexistence','mise run test-tim03-loop-automation-coexistence','production composition/activation seam を直接使うため conservative に再実行'),
(20,'lane20-test-tim03-instrument-transport','mise run test-tim03-instrument-transport','production composition/activation seam を直接使うため conservative に再実行'),
(21,'lane21-test-tim03-production-transport','mise run test-tim03-production-transport','production composition/activation seam を直接使うため conservative に再実行'),
(22,'lane22-test-tim03-dynamic-musical-transport','mise run test-tim03-dynamic-musical-transport','production composition/activation seam を直接使うため conservative に再実行'),
(23,'lane23-test-tim03-frame-boundary-matrix','mise run test-tim03-frame-boundary-matrix','frame/boundary activation exactness の代表 matrix のため再実行'),
(24,'lane24-test-pc-c4-l1','mise run test-pc-c4-l1','out-of-process real ABI binding/composition representative lane のため再実行'),
(25,'lane25-canonical-s1-arbitrary','mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture','S1 artifact matrix は同一 composition/activation path のため corrected mise shape で再実行'),
(26,'lane26-canonical-s2-scheduled-plan-install','mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- --ignored --test-threads=1 --nocapture','S2 scheduled plan install 主 integration lane のため corrected mise shape で再実行'),
(27,'lane27-prek-all-files','mise exec -- prek run --all-files','evidence freeze 後に round-3 final tree で再実行'),
]

rerun = {2,3,4,5,7,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27}

def read_exit(base):
    p = LOG / f'{base}.exit'
    return p.read_text().strip() if p.exists() else '-'

def read_meta(base):
    p = LOG / f'{base}.meta'
    out = {}
    if p.exists():
        for line in p.read_text(encoding='utf-8', errors='replace').splitlines():
            if '=' in line:
                k,v=line.split('=',1); out[k]=v
    return out

def esc(s):
    return str(s).replace('|','\\|').replace('\n','<br>')

rows=[]
for no, oldbase, cmd, reason in lanes:
    if no in rerun:
        if no in (25,26):
            canon = f'r3{oldbase}'
            doubled = canon.replace('canonical','doubled-separator')
            cexit = read_exit(canon)
            dexit = read_exit(doubled)
            meta = read_meta(doubled)
            verdict = 'Pass' if dexit == '0' else ('Fail' if dexit not in ('-','0') else 'NotRun')
            exitcode = f'{cexit} documented-shape / {dexit} corrected-shape'
            raw = f'lane-logs/{canon}.log; lane-logs/{doubled}.log'
            shape = 'corrected mise separator invocation'
            detail = 'documented-shape exit 1 は separator InfrastructureFailure、artifact semantic verdict は corrected mise shape exit 0'
        else:
            base = 'r3lane27-prek-all-files' if no == 27 else 'r3' + oldbase
            exitcode = read_exit(base)
            meta = read_meta(base)
            verdict = 'Pass' if exitcode == '0' else ('Fail' if exitcode != '-' else 'NotRun')
            raw = f'lane-logs/{base}.log'
            shape = 'canonical'
            detail = reason
    else:
        if no == 1:
            base = oldbase
            exitcode = '1 canonical / 0 mirror'
            meta = read_meta(oldbase)
            verdict = 'Pass'
            raw = 'lane-logs/lane01-fmt-check.log; lane-logs/lane01-fmt-check-mirror.log'
            shape = 'round-2 approved mirror maintained'
            detail = 'canonical direct は os error 206 InfrastructureFailure。HEAD/diff identity 確認済み mirror Pass。round-3 では比例選別により維持'
        else:
            base = oldbase
            exitcode = read_exit(base)
            meta = read_meta(base)
            verdict = 'Pass' if exitcode == '0' else ('Fail' if exitcode != '-' else 'NotRun')
            raw = f'lane-logs/{base}.log'
            shape = 'round-2 measurement maintained'
            detail = reason
    sha = meta.get('start_head','-')
    endsha = meta.get('end_head','-')
    rows.append({
        'lane':str(no),'command':cmd,'shape':shape,'os':meta.get('os','-'),'arch':meta.get('arch','-'),
        'sha':sha if sha==endsha else sha+'→'+endsha,'exit':exitcode,'verdict':verdict,'raw':raw,'reason':detail})

aux = [
('aux-webview-check','mise run check-app-webview','r3aux-check-app-webview','webview feature compile cone'),
('aux-webview-lint','mise run lint-app-webview','r3aux-lint-app-webview','webview feature lint cone'),
('aux-native-check','mise run check-app-native','r3aux-check-app-native','synvelis-native feature compile cone'),
('aux-native-lint','mise run lint-app-native','r3aux-lint-app-native','synvelis-native feature lint cone'),
]
for label,cmd,base,reason in aux:
    meta=read_meta(base); ex=read_exit(base)
    rows.append({'lane':label,'command':cmd,'shape':'auxiliary cone lane','os':meta.get('os','-'),'arch':meta.get('arch','-'),'sha':meta.get('start_head','-'),'exit':ex,'verdict':'Pass' if ex=='0' else ('Fail' if ex!='-' else 'NotRun'),'raw':f'lane-logs/{base}.log','reason':reason})

fields=['lane','command','shape','os','arch','sha','exit','verdict','raw','reason']
with (DIR/'lane-ledger-round3.tsv').open('w',encoding='utf-8',newline='') as f:
    w=csv.DictWriter(f,fieldnames=fields,delimiter='\t'); w.writeheader(); w.writerows(rows)

header='| lane | command | verdict | OS/arch | SHA | exit | raw log | reason / selection |\n| --- | --- | --- | --- | --- | --- | --- | --- |'
body='\n'.join('| {} | `{}` | {} | {}/{} | `{}` | {} | {} | {} |'.format(r['lane'],esc(r['command']),r['verdict'],esc(r['os']),esc(r['arch']),esc(r['sha']),esc(r['exit']),esc(r['raw']),esc(r['reason'])) for r in rows)
text=f'''# TIM-03 S2 round-3 mixed-SHA lane ledger

この ledger は `a1046154b2e552be8dd92d9d488b50fec078580a` で再実行した cone lane と、`df38545fbd1755dbb6cc64810aa492a338d78a7f` の実測を維持した直交 lane を混在して記録する。mixed SHA は failure ではなく、Coordinator 指示どおりの比例的選別結果である。選別根拠は `round3-lane-selection.md`、旧 round-2 ledger は `lane-ledger.md` に残る。

{header}
{body}
'''
(DIR/'lane-ledger-round3.md').write_text(text,encoding='utf-8')
print('wrote round3 ledger rows',len(rows))
