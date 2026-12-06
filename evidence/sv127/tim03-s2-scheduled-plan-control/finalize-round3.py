#!/usr/bin/env python3
from pathlib import Path
import subprocess, json, sys, hashlib
from datetime import datetime, timezone

ROOT = Path.cwd()
EV = ROOT / 'evidence/sv127/tim03-s2-scheduled-plan-control'
LOG = EV / 'lane-logs'
MEASURE = 'a1046154b2e552be8dd92d9d488b50fec078580a'

failures=[]

def sh(cmd, check=True):
    print('+', ' '.join(cmd))
    p=subprocess.run(cmd, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    print(p.stdout)
    if check and p.returncode:
        failures.append(('command',cmd,p.returncode))
    return p

# prek end-of-file-fixer expects newline-terminated .exit metadata.
for p in sorted(LOG.glob('r3*.exit')):
    data=p.read_bytes()
    if data and not data.endswith(b'\n'):
        p.write_bytes(data+b'\n')
        print('newline-normalized',p)

# lane 24 regenerates lease-out PC-C4 contract JSON. Restore tracked copies; never commit those side effects.
status=subprocess.run(['git','status','--porcelain','--','evidence/sv101'],text=True,stdout=subprocess.PIPE).stdout.splitlines()
restore_record={
  'restored_at_utc':datetime.now(timezone.utc).isoformat(),
  'pre_restore_status':status,
  'pre_restore_diff_sha256':None,
  'post_restore_status':'',
}
if status:
    print('lease-out sv101 status before restore:')
    print('\n'.join(status))
    diff=subprocess.run(['git','diff','--','evidence/sv101/pc-c4-l1-rt-contract-clap.json','evidence/sv101/pc-c4-l1-rt-contract-vst3.json'],stdout=subprocess.PIPE).stdout
    restore_record['pre_restore_diff_sha256']=hashlib.sha256(diff).hexdigest()
    tracked=[]
    untracked=[]
    for line in status:
        path=line[3:]
        if line[:2].strip() in {'M','D','A'}:
            tracked.append(path)
        elif line.startswith('??'):
            untracked.append(path)
    if tracked:
        sh(['git','checkout','--']+tracked)
    if untracked:
        failures.append(('lease-out-untracked',untracked,0))
    post=subprocess.run(['git','status','--porcelain','--','evidence/sv101'],text=True,stdout=subprocess.PIPE).stdout.strip()
    restore_record['post_restore_status']=post
    print('lease-out sv101 status after restore:',post or 'clean')
    if post:
        failures.append(('lease-out-not-clean',post,0))
else:
    print('lease-out sv101 status: clean')
(EV/'round3-pc-c4-restore.json').write_text(json.dumps(restore_record,indent=2,ensure_ascii=False)+'\n',encoding='utf-8')

# artifact validation report.
sh(['node',str(EV/'validate-artifact-jsonl.mjs')])

# round-3 mixed SHA ledger.
sh(['python',str(EV/'build-round3-ledger.py')])

# strict artifact SHA/row/flag validation for current measurement HEAD.
artifact_paths=[
 ROOT/'evidence/sv127/tim03-s1-arbitrary-interior-scheduling/clap.jsonl',
 ROOT/'evidence/sv127/tim03-s1-arbitrary-interior-scheduling/vst3.jsonl',
 ROOT/'evidence/sv127/tim03-s2-scheduled-plan-install/clap.jsonl',
 ROOT/'evidence/sv127/tim03-s2-scheduled-plan-install/vst3.jsonl',
]
for p in artifact_paths:
    rows=[json.loads(x) for x in p.read_text(encoding='utf-8').splitlines() if x.strip()]
    shas={r.get('synvelis_sha') for r in rows}
    flags=all(r.get('fake_evidence_promoted') is False and r.get('partial_staging_observed') is False and r.get('late_quantization_observed') is False for r in rows)
    expected=35 if 's1-arbitrary' in str(p) else 77
    ok=len(rows)==expected and shas=={MEASURE} and flags and not any(r.get('verdict')=='fail' for r in rows)
    print(p,'rows',len(rows),'sha',sorted(shas),'flags',flags,'strict',ok)
    if not ok:
        failures.append(('artifact-strict',str(p),0))

# core lane exit summary.
exits=[]
for p in sorted(LOG.glob('r3*.exit')):
    exits.append((p.stem,p.read_text().strip()))
print('round3 exits:')
for name,code in exits:
    print(name,code)
bad=[x for x in exits if not (x[1]=='0' or 'canonical' in x[0] and x[1]=='1')]
if bad:
    failures.append(('round3-exit',bad,0))

if failures:
    print('FINALIZE FAILURES',failures)
    sys.exit(1)
print('finalize-round3 checks passed')
