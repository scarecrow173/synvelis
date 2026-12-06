#!/usr/bin/env python3
from pathlib import Path
import re, sys

body=Path('target/pr-896-round3-body.md').read_text(encoding='utf-8')
fail=[]
def need(label, cond):
    print(label, 'ok' if cond else 'MISSING')
    if not cond: fail.append(label)

need('Refs #127 once in opening', body.startswith('Refs #127\n'))
need('no English close/fix/resolve keywords', not re.search(r'(?i)\b(close[sd]?|fix(?:e[sd])?|resolve[sd]?)\b', body))
need('Issue acceptance section', '## Issue acceptance 別結果' in body)
need('Issue row count at least 8', body.count('| Issue acceptance')==1 and len(re.findall(r'^\| [^|]+ \| (?:Pass|Partial|NotRun|Unsupported|InfrastructureFailure) \|', body, re.M)) >= 18)
need('S2 acceptance 1-10 labels', all(f'{i}.' in body for i in range(1,11)))
need('27 numeric lane rows', len(re.findall(r'^\| (?:[1-9]|1\d|2[0-7]) \| `', body, re.M))==27)
need('Runtime Verification', 'Runtime Verification' in body)
need('Formal Verification', 'Formal Verification' in body)
need('independent review', 'independent review' in body and 'NotRun' in body)
need('branch CI/main Daily CI distinction', 'branch CI' in body and 'main Daily CI' in body)
need('checks disclosure', 'checks なし' in body)
need('fmt disposition', 'os error 206' in body and 'fmt-check-mirror.md' in body)
need('separator disposition', 'corrected separator shape' in body and 'separator-disposition.md' in body)
need('matrix flags', 'fake=false' in body and 'partial=false' in body and 'late=false' in body)
need('SHA chain', 'evidence-sha-chain.md' in body)
need('lease disposition', 'lease deviation/ask' in body and 'out-of-lease-artifact-disposition.md' in body)
need('docs index disposition', 'docs index' in body and 'Coordinator' in body)
if fail:
    print('FAIL',fail)
    sys.exit(1)
print('pr body required disclosure check passed')
