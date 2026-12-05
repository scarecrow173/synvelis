---
id: "SPEC-SV115PRF543DCED7RQ9X"
type: "spec"
status: "approved"
title: "sv#115 post-rf1191 provisioned consumer rerun evidence gate"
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
  implemented-by:
    - "docs/designs/sv115-post-rf1191-provisioned-rerun.md"
  depends-on:
    - "docs/specs/issue-115-virtual-endpoint.md"
    - "docs/specs/issue-115-virtual-endpoint-provisioning.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "evidence/sv115/issue-115-virtual-endpoint-provisioned-consumer-rerun-543dced7.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by:
    - "docs/designs/sv115-post-rf1191-provisioned-rerun.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv115-post-rf1191-provisioned-rerun.md"
  references:
    - "https://github.com/scarecrow173/ruviform/issues/1191"
    - "https://github.com/scarecrow173/ruviform/issues/1186"
    - "https://github.com/scarecrow173/ruviform/issues/1118"
  defers: []
  deferred-by: []
---

# sv#115 post-rf1191 provisioned consumer rerun — 仕様

## 目的

pinned Ruviform revision `543dced72218c93df510896a618024fe4eb80748` を使う default branch の manual-only consumer acceptance run を観測し、artifact を検収して、Windows virtual endpoint EXT-L3 Recorder case の verdict を evidence へ転記する。本仕様は evidence-producing gate の仕様であり、sv#115 全体の終了判定仕様ではない。

対象 run は post-rf1191 pin を使うが、consumer acceptance lane は recorder round-trip を実行する lane であり、Ruviform fault-case harness の eject/remove/recreate/overflow injection を直接実行する laneではない。この境界を evidence と verdict へ反映する。

## 要求

| ID | 要求 | 要求状態 |
| --- | --- | --- |
| PRF-1 | dispatch 時点の main HEAD full SHA を `expected_sha` に指定し、run の `headSha`、workflow `github_sha`、checkout 後 `target_sha`、terminal RunMetadata `sha` の一致を確認する | Required |
| PRF-2 | `Cargo.lock` の Ruviform source が単一 revision `543dced72218c93df510896a618024fe4eb80748` であり、workflow が checkout した actual revision と一致することを確認する | Required |
| PRF-3 | foreground `gh run watch --exit-status` で run を完了まで観測し、job conclusion と acceptance verdict を分離する | Required |
| PRF-4 | consumer evidence artifact と cleanup artifact を download し、terminal RunMetadata、readiness gate、provision state、run manifest、harness stdout/stderr/exit code、cleanup state/log の有無と内容を artifact 実物から検収する | Required |
| PRF-5 | terminal RunMetadata がちょうど 1 件で、`result`、`repo`、`sha`、`level`、`environment_kind`、`oracle`、GitHub run evidence、Ruviform lock/checkout revision evidence を個別に照合する | Required |
| PRF-6 | rf#1118-class output timestamp regression signature を harness stdout/stderr、terminal RunMetadata、verdict record、raw run log から確認し、観測範囲を限定して記録する | Required |
| PRF-7 | rf#1191 / rf#1186 の settled facts を正直に分離する。open-stream typed invalidation は現行 virtual endpoint architecture では正式 Unsupported、recreate + endpoint re-enumeration + manual clean reopen は別 capability の Pass、positive overflow injection は正式 Unsupportedである。今回の consumer run で検証していない capability を Pass/Fail にしない | Required |
| PRF-8 | Pass/Fail/NotRun/Unsupported/証拠不備を acceptance vocabulary で受入条件行ごとに記録し、provisioning/cleanup 成功や job green を Pass へ転用しない | Required |
| PRF-9 | workflow、harness、production code、`.github`、`Cargo.lock`、Ruviform source を変更しない。lease 外修正が必要な場合は変更せず Coordinator へ確認する | Required |
| PRF-10 | pstack Verification 分類を evidence と PR 本文の両方へ記録する | Required |

## 非要求

- typed invalidation や positive overflow injection の Pass 化。
- consumer Fail を緑化するための oracle/workflow/harness 緩和。
- local machine での provisioning。
- GUI Option B、fault injection 拡張、macOS/Linux/physical acceptance。
- docs index の更新。
- sv#115 の終了判定。

## verdict vocabulary

EXT-L3 Pass evidence 候補は、terminal RunMetadata `result=pass`、harness exit code `0`、全 provenance 一致、consumer evidence artifact upload 成功、artifact 欠損なしの場合に限る。`result=fail` は consumer Fail、`result=not-run` は acceptance NotRun、metadata 欠損・複数件・parse 失敗・provenance mismatch・artifact 不備は証拠不備とする。readiness 未到達は consumer product Fail と混同しない。
