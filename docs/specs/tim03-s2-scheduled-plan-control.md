---
id: "SPEC-aiS127s2Tm03PlanCtl"
type: "spec"
status: "approved"
title: "TIM-03 S2 scheduled plan control"
created: "2026-12-06"
updated: "2026-12-06"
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
    - "docs/designs/tim03-s2-scheduled-plan-control.md"
  depends-on:
    - "docs/specs/tim-03-arbitrary-interior-scheduling.md"
    - "docs/specs/tim03-s1-scheduled-transport-command.md"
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
    - "docs/test-specs/tim03-s2-scheduled-plan-control.md"
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 S2 scheduled plan control — Spec

## 目的と範囲

本仕様は Issue #127 TIM-03 arbitrary interior scheduling chain の S2 consumer implementation partial slice を定める。対象は consumer-owned `PlanInstallLedger`、scheduled automation parameter batch、scheduled MIDI plan install、scheduled musical refresh install である。S1 が実装した commands-only scheduled transport seam、absolute-due materialization、atomic control group、correlation receipt drain を再利用し、再実装しない。

S2 は次を実装しない。S3 の negative rows、RT allocation guard の明示化、natural-loop-wrap positive row、cross-processor synchronization、production scan/registry、RF#628 fixed PCM/Event oracle 統合、GUI-L2/EXT-L3、3OS 最終受入である。S2 対象外の入力は silent ignore にせず、既存の typed rejection または明示的な Unsupported verdict に残す。

## install lifecycle と event lifecycle

plan install の lifecycle と plan 内 event の delivery lifecycle を分ける。install lifecycle は少なくとも `Prepared`、`Queued`、`Scheduled`、`Applied`、`Rejected` を持つ。`Prepared` は validation/mint 成功、`Queued` は atomic control group の enqueue 成功、`Scheduled` は upstream group commit 後に scheduler pending へ入ったこと、`Applied` は correlation echo を持つ scheduler receipt が apply を確認したこと、`Rejected` は typed rejection を意味する。bounded correlation window 外となった attribution は成功でも失敗でもなく `Expired` とする。

event lifecycle は少なくとも `Prepared`、`Scheduled`、`Dispatched`、`Dropped`、`Reported`、`Unavailable` を持つ。future install に含まれる event は、containing plan が apply されるまで delivery candidate でない。install staging 時点で `Scheduled` や `PlanReplaced` にしない。upstream `ParamDispatchLedger` は event projection の材料であり、install lifecycle の semantic 正本にしない。

## replacement rule

future install A が apply されるまで、A generation の entries を `PlanReplaced` にしない。後続 install B が apply された時点で、A generation の未配送 entries だけを `Dropped(PlanReplaced)` にする。same-due A→B は caller batch order で upstream stable FIFO に入れ、B を最終 live plan とする。rejection、late、vault、stamp failure の因果を receipt にない情報から捏造しない。

## scheduled batch semantics

`ScheduledControlBatch` は transport command、automation parameter batch、musical plan install、MIDI plan install を caller batch order で保持する。暗黙の sort、kind ごとの再優先度付け、cross-processor synchronization は行わない。same due の適用順は upstream stable FIFO に委ねる。

`ScheduledTransportApplicationRequest.automation` は beat-domain evaluation instant と window-relative install coordinateを持つ。`musical_plan_install` は production project snapshot から mint する musical refresh plan の install coordinateである。MIDI plan install は現行 staged clip MIDI を含む replacement plan であり、TIM-02 の staged MIDI invariant を変更しない。staged MIDI は全 plan に merge する既存責務を維持する。

## conversion と validation の責務

beat-domain automation input の beat→media conversion は app-level transport application seam が project tempo map compile と verified frame base で 1 回だけ行う。rounding/quantization を導入しない。整数 media position を表現できない場合は `PositionUnrepresentable` 系で拒否する。

schedule validation は boundary/window owner、pin validation は `PluginBindingSession`、generation/provenance gate は `RoutingControlDispatch`、receipt/trace correlation は `DispatchTraceAdapter` が所有する。各 gate を複製しない。oracle 成功前に upstream へ push せず、enqueue/group validation failure では mirror/ledger/trace を成功状態へ進めない。

## stamped/unstamped install

automation parameter batch が capability-gated parameter event を含む場合、validated writes/musical source/schedule から mint した plan を `InstallPlanStamped` として stage する。capability generation、frame base、graph/binding provenance、wrong-target guard は既存 owner が検査する。unstamped `InstallPlan` を使うのは、その kind が capability stamp を必要としない場合に限る。musical refresh と MIDI-only reinstall は新規 parameter write を導入しないため unstamped を許容するが、preserved parameter event を含む場合は既存 token による validation を通した stampを使う。

## correlation と receipt

correlation token は consumer が mint する。node surface 内で monotonic/non-zero とし、in-flight item と衝突しない。transport command correlation と plan install correlation は同じ counter から採番して衝突を避ける。upstream token は opaque であり、consumer は echo だけを attribution に使う。

`ScheduledControlAccepted` は group validation/commit evidence であり per-item apply ではない。apply は correlation echo を持つ scheduler receiptで確認する。`requested_frame`、`applied_frame`、`clock_epoch`、receipt generation を区別し、frame 数値だけから epoch を推測しない。late rejection は callback head への quantize/clamp ではなく Exact な失敗 evidence とする。

## backward compatibility

legacy `control_apply_transport`、`control_tick`、`dispatch_params`、`dispatch_midi` の immediate head semantics と QueueFull/requeue observability を変更しない。S1 commands-only rows と TIM-02 staged clip MIDI invariant を非回帰とする。S2 の seam は additive であり、既存 report shape を黙って変更しない。
