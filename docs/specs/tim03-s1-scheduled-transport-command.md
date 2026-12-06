---
id: "SPEC-aiS127s1Tm03SchedCmd"
type: "spec"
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
  implements: []
  implemented-by:
    - "docs/designs/tim03-s1-scheduled-transport-command.md"
  depends-on:
    - "docs/specs/tim-03-arbitrary-interior-scheduling.md"
    - "docs/specs/tim-03-transport-application.md"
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

# TIM-03 S1 scheduled transport command — Spec

## 目的と範囲

本仕様は Issue #127 TIM-03 arbitrary interior scheduling chain の S1 consumer implementation partial slice を定める。対象は commands-only の scheduled transport command であり、production composition から real ABI plugin まで、次回観測物理 window 内の任意 frame offset に transport command を fail-closed に適用する。

S1 は次を実装しない。scheduled plan install、scheduled param/MIDI、cross-kind ordering、PlanInstallLedger 2 層 lifecycle、trace rewrite、offline exact、GUI-L2/EXT-L3、macOS/Linux runtime 受入である。request 型が将来の `automation` / `musical_plan_install` field を持つ場合、非 `None` は silent ignore ではなく typed rejection とする。

## 時間座標

2 つの座標を混同しない。

- apply coordinate: command を RT scheduler へ適用する物理 engine frame。public input は次回観測 window head からの `WindowSchedule.offset_frames` のみである。
- content position coordinate: seek、loop start/end などが指す musical/media timeline の位置。public input は project beat-domain であり、project tempo map と verified frame base で 1 回だけ media conversion する。

absolute engine frame、clock epoch、beat-domain schedule instant は caller input にしない。evidence の `absolute_apply` は診断出力であり、次回入力へ再利用しない。

## Public API semantics

`WindowSchedule { offset_frames }` は半開区間 `[0, window_frames)` の apply coordinate とする。`WINDOW_HEAD` は `offset_frames = 0` の定数である。`ScheduledTransportApplicationCommand` は `TransportApplicationCommand` と `WindowSchedule` を組にし、`ScheduledTransportApplicationRequest.commands` の順序は semantic caller batch order として保存する。

`SessionRoutingEngine::control_apply_transport_scheduled` は次を行う。

1. project tempo map compile と verified frame base により beat-domain payload を call 内 1 回だけ conversion する。
2. 直近の成功 `ObservedBlock` series から次回 window head/frame count を導く。engine cursor を使わない。
3. 全 command について `offset_frames < window_frames` を検査する。`offset_frames >= window_frames` は `ScheduleOutOfWindow` とし、window end/head へ clamp しない。
4. conversion が整数 media position を返せない場合は既存どおり `PositionUnrepresentable` 系で拒否する。rounding/quantization を導入しない。
5. routing control surface へ commands-only atomic batch を渡し、surface mirror epoch + predicted window head + offset から absolute `EngineFrame` を materialize させる。

`ScheduledTransportApplicationReport` は conversion、window、loop-wrap oracle、boundary plan、`ScheduledCommandEvidence { schedule, absolute_apply, command, correlation }` を返す。この evidence は atomic enqueue/staging evidence であり、per-item apply evidence ではない。

## Atomic staging と receipt semantics

scheduled path は個別 `control.request(cmd, due)` へ分解しない。boundary oracle 成功後にだけ upstream `ScheduledControlGroup` を構築し、`PluginNodeControl::schedule_control_group` へ all-or-nothing enqueue する。empty、too large、queue/retention full、foreign frame base、oracle refusal、generation/provenance mismatch で mirror/ledger/trace を成功状態へ進めない。

correlation token は caller input ではなく consumer が mint する。node/restart epoch ごとに monotonic・non-zero であり、in-flight item の衝突を避ける。upstream は token を解釈せず echo だけを行う前提とし、consumer は echo を receipt/evidence correlation に使う。

`ScheduledControlAccepted` は group validation/commit resolution evidence であり、per-item apply ではない。apply は scheduler receipt の `Applied`、`applied_frame`、correlation echo で判断する。late rejection、atomic rejection、fault は成功にしない。

## Rejection contract

少なくとも次を typed failure として扱う。missing surface/frame base/observed window、tempo compile failure、unrepresentable position、invalid loop range、empty batch、unsupported S1 field、`ScheduleOutOfWindow`、schedule window unavailable、inactive generation、stale surface/provenance、boundary oracle refusal、atomic group construction/enqueue failure、upstream late rejection、atomic group rejectionである。

`B = W` は valid positive ではなく window-end negative とする。`B > W` または `B >= W` を clamp しない。drain 時点で過去の absolute apply は callback head へ quantize/clamp せず、upstream typed late rejection として残る。

## Legacy compatibility

既存 `SessionRoutingEngine::control_apply_transport` の public signature、戻り値、head-only evidence、QueueFull mid-batch partial staging observability semantic は S1 で変更しない。S1 の atomic scheduled group へ置き換えない。理由と後続判断点は design 文書に記録する。
