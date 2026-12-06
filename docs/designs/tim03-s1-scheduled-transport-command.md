---
id: "DESIGN-aiD127s1Tm03SchedCmd"
type: "design"
status: "approved"
title: "TIM-03 S1 scheduled transport command"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/127"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/specs/tim03-s1-scheduled-transport-command.md"
  implemented-by: []
  depends-on:
    - "docs/designs/tim-03-arbitrary-interior-scheduling.md"
    - "docs/designs/tim-03-transport-application.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/tim03-s1-scheduled-transport-command.md"
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 S1 scheduled transport command — Design

## 採用設計

S1 は commands-only の additive seam とする。app layer は public beat-domain payload conversion と window-relative validation を所有し、player routing control surface は generation/provenance gate、clock epoch、absolute apply materialization、correlation mint、boundary oracle、atomic group enqueue を所有する。upstream scheduler/node は atomic group validation/commit、same-due stable FIFO、apply/late rejection receipt を所有する。責務を複製しない。

## Upstream contract の再確認

既存 design 文書は ruviform `8ed7cd7d` 時点で upstream contract 不在と判断したが、現行 pin `437aaa8ab81a23c92915573dcd56c50fbb817899` には次が存在する。`ScheduledControlGroup`、`PluginNodeControl::schedule_control_group`、absolute-due `EngineFrame`、correlation token、atomic rejection report、fail-closed `ApplyInPast`、same-due stable FIFO である。したがって S1 は pin を変更せず upstream contract を利用する。upstream test の成功は consumer Pass の代用にしない。

## 型と責務

- `WindowSchedule`: public apply coordinate の唯一の入力表現。`WINDOW_HEAD` は互換 evidence のための定数だが、legacy API を wrapper 化しない。
- `ScheduledTransportApplicationCommand`: public command と schedule の組。
- `ScheduledTransportApplicationRequest`: commands-only。`automation` / `musical_plan_install` は形状だけ持ち、S1 では `Some` を typed rejection にする。
- `ScheduledTransportApplicationReport` / `ScheduledCommandEvidence`: conversion、window、atomic staging、correlation、absolute apply evidence。
- player 側 `ScheduledControlBatch` / `ScheduledTransportControl`: app public型と upstream の間の boundary representation。時間 conversion は行わず、表現ドリフトを避けて conversion owner は app seam 1 箇所に保つ。

## 実行フロー

1. `control_apply_transport_scheduled` は musical transport refresh、frame base、直近 `ObservedBlock`、window frame count、empty/unsupported/out-of-window を検査する。
2. 既存 `convert_transport_application_inputs` を使い、beat-domain payload を project tempo map + verified frame base で conversion する。loop end <= start は既存どおり拒否する。
3. 次回 window headと window frames、converted commands、offsets を `ScheduledControlBatch` として surface へ渡す。
4. surface は current surface、clock epoch divergence、RT active generation、boundary provenanceを 1 箇所で gate する。
5. surface mirror epoch + predicted window head + offset から absolute `EngineFrame` を checked arithmetic で materialize する。caller absolute frame は存在しない。
6. node-local monotonic non-zero counterから correlation tokenを mint する。失敗した token を再利用せず、in-flight collisionを避ける。
7. `ProcessBoundarySession` は offset を oracle partitioning に使い、upstream へは absolute frameだけを渡す。oracle成功前に group enqueueしない。
8. group は upstream `schedule_control_group` 1 message として enqueueする。`CTRL_DRAIN_MAX` は item分割しない。成功時だけ commanded mirror evidence を進める。
9. drainでは `ScheduledControlAccepted`/`ScheduledControlRejected` を `DispatchCycle.scheduled_control` に投影し、通常 receipt の correlation echoと区別する。`Accepted` を apply に昇格しない。

## Legacy decision point（必須記録）

S1 は legacy `control_apply_transport` を untouched のまま残す。理由は次のとおり。

1. backward compatibility: 既存 caller と evidence は `(command, 0)` head staging を前提にする。
2. 現行 legacy path は `QueueFull` 発生時に先に push 済み command が残る partial staging observability を持つ。
3. upstream atomic group は all-or-nothing であり、同じ failure shape を持たない。
4. atomic groupへ置き換えると既存テストが観測する report shape/evidence semanticを黙って変える。
5. 両立設計（compatibility wrapper化、atomic observabilityの整合）は後続 slice の design判断とする。

したがって `WINDOW_HEAD` は新しい scheduled API の座標定数として提供するが、legacy API をその wrapper に変更しない。

## RT/non-RT境界

consumer の追加処理は non-RT control plane に閉じる。RT callback 内で新しい allocation、blocking、boundary oracle再評価を行わない。oracleと group construction/enqueueは non-RTで行い、RT側は upstream bounded drain/schedulerに留める。`test-rt` で NoAlloc/NoBlock 非回帰を確認する。

## Mirror honesty

commanded mirror は successful atomic enqueue 後にだけ進める。ただし mirror/ledger/trace を apply receipt と混同しない。特に drain cap race で group commitが後の callbackへ送られた場合、`ScheduledControlAccepted` は存在しても scheduler receiptは `ApplyInPast` を返し得る。evidence は receipt/faultの terminal outcomeを優先し、Accepted を成功と表記しない。
