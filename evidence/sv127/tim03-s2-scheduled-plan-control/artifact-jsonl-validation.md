# artifact JSONL validation

round-3 worker が lane 25/26 の current-main merge 後再実行で確認した artifact JSONL の構造検査である。Pass は schema、必須 field、false flags、delivery flags、fail row なしを意味し、canonical mise lane verdict とは分ける。

## S1 evidence/sv127/tim03-s1-arbitrary-interior-scheduling/clap.jsonl

- rows: 35
- verdicts: pass=29, unsupported=6
- synvelis_sha: a1046154b2e552be8dd92d9d488b50fec078580a
- schema tim03-arbitrary-interior-scheduling/v1: true
- fake/partial/late flags all false: true
- duplicate/missing/stale delivery all false: true
- required fields present: true
- unsupported categories: tiny-edge/upstream limitation=6
- validation verdict: Pass

## S1 evidence/sv127/tim03-s1-arbitrary-interior-scheduling/vst3.jsonl

- rows: 35
- verdicts: pass=29, unsupported=6
- synvelis_sha: a1046154b2e552be8dd92d9d488b50fec078580a
- schema tim03-arbitrary-interior-scheduling/v1: true
- fake/partial/late flags all false: true
- duplicate/missing/stale delivery all false: true
- required fields present: true
- unsupported categories: tiny-edge/upstream limitation=6
- validation verdict: Pass

## S2 evidence/sv127/tim03-s2-scheduled-plan-install/clap.jsonl

- rows: 77
- verdicts: pass=54, unsupported=23
- synvelis_sha: a1046154b2e552be8dd92d9d488b50fec078580a
- schema tim03-arbitrary-interior-scheduling/v1: true
- fake/partial/late flags all false: true
- duplicate/missing/stale delivery all false: true
- required fields present: true
- unsupported categories: same-position param oracle limitation=11, tiny-edge/upstream limitation=12
- validation verdict: Pass

## S2 evidence/sv127/tim03-s2-scheduled-plan-install/vst3.jsonl

- rows: 77
- verdicts: pass=54, unsupported=23
- synvelis_sha: a1046154b2e552be8dd92d9d488b50fec078580a
- schema tim03-arbitrary-interior-scheduling/v1: true
- fake/partial/late flags all false: true
- duplicate/missing/stale delivery all false: true
- required fields present: true
- unsupported categories: same-position param oracle limitation=11, tiny-edge/upstream limitation=12
- validation verdict: Pass

全体 validation verdict: Pass
