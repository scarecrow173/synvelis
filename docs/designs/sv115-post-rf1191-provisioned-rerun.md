---
id: "DESIGN-SV115PRF543DCED7KQ2M"
type: "design"
status: "approved"
title: "sv#115 post-rf1191 provisioned consumer rerun evidence gate design"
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
  implements:
    - "docs/specs/sv115-post-rf1191-provisioned-rerun.md"
  implemented-by: []
  depends-on:
    - "docs/designs/issue-115-virtual-endpoint.md"
    - "docs/designs/issue-115-virtual-endpoint-provisioning.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/sv115-post-rf1191-provisioned-rerun.md"
    - "evidence/sv115/issue-115-virtual-endpoint-provisioned-consumer-rerun-543dced7.md"
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv115-post-rf1191-provisioned-rerun.md"
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/sv115-post-rf1191-provisioned-rerun.md"
  references: []
  defers: []
  deferred-by: []
---

# sv#115 post-rf1191 provisioned consumer rerun — 設計

## 設計方針

本 gate は観測と転記だけを行う。workflow、harness、production code、driver、provisioning script は変更しない。default branch の manual-only workflow が ephemeral `windows-2025` runner 上で pinned Ruviform source を checkout し、provision → readiness → canonical `mise run test-recording-virtual-endpoint` → artifact upload → cleanup → verdict 評価を行う。Worker はその run を dispatch し、artifact 実物を parse して evidence を作る。

acceptance verdict の権威は terminal RunMetadata と provenance 照合である。job conclusion、artifact の存在だけ、provision script exit code、cleanup 成功、upstream Ruviform Pass、headless Pass は Pass の根拠にしない。

## canonical chain

次の tuple を1つの観測として扱う。

- consumer target SHA: run `headSha`、workflow `github_sha`、checkout 後 `target_sha`、`expected_sha` input、terminal RunMetadata `sha`。
- Ruviform revision: Synvelis `Cargo.lock` single lock revision、workflow が記録した `ruviform-lock-revision.txt`、actual checkout revision、terminal RunMetadata evidence。
- run identity: run id、attempt、ref、workflow name、runner image、artifact名。

いずれかが不一致なら証拠不備であり、fail-closed を緩めない。main HEAD が dispatch 後に進んでも、観測対象は dispatch 時に確定した SHA の runである。

## artifact 検収の責務

verdict step の summary を転記するだけにしない。download した artifact から次を独立に検査する。

- run-metadata directory に terminal RunMetadata JSON がちょうど 1 件あること。
- `result`、`repo`、`sha`、`level`、`environment_kind`、`oracle`、GitHub run evidence、Ruviform lock/checkout revision evidence。
- readiness gate、provision state、provisioning artifact manifest、run manifest、harness stdout/stderr、harness exit code。
- cleanup wrapper/state/log、residue check、cleanup artifact manifest。
- artifact archive bytes、sha256、entry inventory、retention/expires_at。

容量の大きい log、driver package、cert binary は repository へコミットせず、artifact名、run URL、retention、sha256 で参照する。terminal metadata、readiness、manifest、state、revision、verdict 相当の機械可読 record だけを `evidence/sv115/run-<run_id>/` へ保存する。

## rf#1191 / rf#1186 の境界

rf#1191 harness improvements は pinned source に含まれるが、consumer acceptance laneは fault-case harness を実行しない。したがって capability bits、eject precheck/stimulus separation、remove/recreate fallback、positive overflow injection の artifact が consumer/cleanup artifact に現れない場合は、それを failure ではなく lane 境界として記録する。

settled facts は次の通り扱う。

- open-stream typed invalidation: 現行 virtual endpoint architecture では正式 Unsupported（`invalidated 0/control error 0/endpoint active`）。
- recovery capability: recreate + endpoint re-enumeration + manual clean reopen は Pass。
- positive overflow injection: 正式 Unsupported。

consumer run はこれらの capability を直接検証しない。typed invalidation Unsupported を Fail へ格下げせず、recreate/manual reopen Pass や positive overflow Unsupported を consumer verdictへ混ぜない。

## rf#1118-class regression 観測

output probe の timestamp regression は consumer harness の Fail 条件である。本 gate では harness stdout/stderr、terminal RunMetadata、verdict record、raw run log を scanningし、`output timestamp regressions`、mid-stream backward-then-catch-up 系 signature の有無を記録する。signature ゼロはこの run 範囲の非回帰観測であり、rf#1118 全体の形式的保証ではない。signature がある場合は terminal RunMetadata の verdict に従い consumer Fail として記録し、NotRun や infrastructure failure へ変えない。

## 運用 verdict と consumer verdict の分離

readiness、provisioning、cleanup、artifact upload、job conclusion は運用観測として記録する。これらの成功は Pass evidence ではない。逆に cleanup 運用失敗や artifact upload 失敗が consumer verdict と無関係な場合も、その区別を記録する。provisioning readiness 未到達は acceptance-not-runであり、consumer product Fail と混同しない。

## 変更禁止と escalation

run が Fail、artifact 不備、証拠不備でも、この slice では直さない。workflow/harness/provisioning script/production code に修正が必要な場合は、証拠を記録して Coordinator へ確認する。oracle 意味論を弱める変更、Pass にするための条件緩和、期待値改竄は行わない。
