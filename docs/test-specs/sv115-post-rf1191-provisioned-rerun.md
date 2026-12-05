---
id: "TSPEC-SV115PRF543DCED7N8QW"
type: "test-spec"
status: "approved"
title: "sv#115 post-rf1191 provisioned consumer rerun test-spec"
created: "2026-12-06"
updated: "2026-12-06"
owners: []
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/115"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "docs/specs/sv115-post-rf1191-provisioned-rerun.md"
    - "docs/test-specs/issue-115-virtual-endpoint.md"
    - "docs/test-specs/issue-115-virtual-endpoint-provisioning.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "evidence/sv115/issue-115-virtual-endpoint-provisioned-consumer-rerun-543dced7.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/designs/sv115-post-rf1191-provisioned-rerun.md"
  derived-by: []
  verifies:
    - "docs/specs/sv115-post-rf1191-provisioned-rerun.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# sv#115 post-rf1191 provisioned consumer rerun — test-spec

## 対象 lane

canonical acceptance lane は default branch の manual workflow `virtual-endpoint-consumer-acceptance.yml` 内で実行される `mise run test-recording-virtual-endpoint` である。worker は local provisioning を行わない。local endpoint 不在 host での `result=not-run` は EXT-L3 Pass にしない。

## test matrix

| ID | 対象 | 実行/観測 | Expected | verdict |
| --- | --- | --- | --- | --- |
| PRF-D1 | dispatch provenance | `gh workflow run ... -f expected_sha=<main HEAD>`、run view、raw log | `expected_sha`、run `headSha`、checkout HEAD、workflow `github_sha` が一致 | 一致なら evidence 有効。不一致なら証拠不備 |
| PRF-W1 | watch | foreground `gh run watch <run_id> --exit-status` | run 完了まで待つ。job conclusion は acceptance verdict と分離する | watch exit status を記録 |
| PRF-A1 | artifact inventory | `gh run download` と artifact API | consumer/cleanup artifact が存在し、archive sha256、entry inventory、retention を記録 | 欠損なら証拠不備 |
| PRF-M1 | terminal RunMetadata | artifact 実物を parse | ちょうど 1 件、`result` と全 provenance が一致 | Pass/Fail/NotRun/証拠不備の主判定 |
| PRF-C1 | canonical chain | run manifest、revision files、`Cargo.lock` | target SHA tuple と Ruviform lock/checkout revision `543dced72218c93df510896a618024fe4eb80748` が一致 | 不一致なら証拠不備 |
| PRF-T1 | rf#1118-class scan | harness stdout/stderr、metadata、verdict、raw log | `output timestamp regressions` と backward-then-catch-up 系 signature を記録 | ゼロならこの run 範囲の非回帰観測。検出時は RunMetadata verdict に従う |
| PRF-R1 | rf#1191/rf#1186 boundary | artifact scanと upstream settled facts 照合 | capability bits/eject/remove-recreate/overflow injection を consumer verdict と分離 | 未実施は NotRun/Unsupported。Pass 期待にしない |
| PRF-O1 | operational verdict | readiness/provision/cleanup state | readiness、provision、cleanup、residue を consumer verdict と分離して記録 | 運用成功を Pass に転用しない |

## verdict rule

- EXT-L3 Pass evidence 候補: terminal RunMetadata `result=pass`、harness exit code `0`、全 provenance 一致、consumer artifact upload 成功、artifact 欠損なし。
- consumer Fail: terminal RunMetadata `result=fail`。
- acceptance NotRun: readiness 未到達または terminal RunMetadata `result=not-run`。
- Unsupported: rf#1191/rf#1186 で正式に Unsupported と確定した capability。今回の consumer laneで Pass/Fail を再判定しない。
- 証拠不備: metadata 欠損/複数件/parse失敗、SHA/rev mismatch、harness crash、artifact upload 失敗、artifact 不備。

## canonical local validation

この slice は evidence/docs-only で production/test/harness を変更しない。したがって recording package の local check/lint/test lane は変更範囲に比例する必須検証に含めない。実施する canonical 入口は次である。

1. `mise run lint-actions`
2. `mise run fmt-check`
3. `mise run check-ruviform-rev`
4. `mise exec -- prek run --all-files`
5. `mise run sync-ui-deps` は ignored 生成物の stale を直す必要がある場合だけ

Windows long path により `fmt-check` が `os error 206` で起動できない場合は、同一 base commit の short-path mirror worktree に diff を再適用して検証だけ実行する。mirror は commit 対象外とし、implementation/commit は Dispatch worktree に残す。`os error 206` を Pass としない。

## pstack Verification 分類

- Runtime Verification: manual dispatch した canonical acceptance lane、artifact parse、forensic scan、canonical local validation。
- Formal Verification: 本 gate では実行しない。形式検証モデルや証明器を対象としないため NotRun/NotApplicable。
- GUI-L2/physical/macOS/Linux EXT-L3: 本 gate 対象外。NotRun/後続。

同じ分類と verdict を PR 本文 `## Verification` に転記する。
