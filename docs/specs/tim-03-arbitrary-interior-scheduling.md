---
id: "SPEC-aiS127qW8Ln4KrTzVmXy"
type: "spec"
status: "approved"
title: "TIM-03 arbitrary interior scheduling"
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
    - "docs/designs/tim-03-arbitrary-interior-scheduling.md"
  depends-on:
    - "docs/specs/tim-03-frame-boundary-matrix.md"
    - "docs/specs/tim-03-transport-application.md"
    - "docs/specs/tim-03-automation-frame-matrix.md"
    - "docs/specs/tim-03-production-musical-transport.md"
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
    - "docs/test-specs/tim-03-arbitrary-interior-scheduling.md"
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 arbitrary interior scheduling — Spec

## 目的

production public seam が、window head (`due = 0`) だけでなく、観測済み次回物理 window 内の任意 frame offset に transport command、musical plan install、param batch install を正確に schedule できるようにする。本書は後続 implementation slice の public semantics と拒否契約を定める design-only partial slice であり、Issue #127 の実装完了または受入完了ではない。

## 背景と問題

現行 production seam は conversion 済み command を `(command, 0)` へ固定し、valid interior rows は `unsupported-by-current-production-seam` と記録される。下位の `ProcessBoundarySession` と pinned ruviform `PluginNodeControl` には due-aware の入口が存在するが、production public seam、ledger/trace、oracle、real ABI evidence がそれを end-to-end で表現していない。

さらに pinned upstream contract では control message の due が「実際に drain された callback head からの相対 frame」である。window prediction race があると、consumer が検査した window とは別の window に適用され得る。Exact の証拠を主張するには、absolute apply frame を consumer mirror から決め、遅れた control を RT callback で fail-closed に拒否する upstream contract が必要である。

## 用語と時間座標

本仕様は 2 つの時間座標を混同しない。

| 座標 | 意味 | public input | 所有者 |
| --- | --- | --- | --- |
| apply coordinate | command/plan install が RT scheduler に適用される物理 engine frame | 次回 window head からの `WindowSchedule.offset_frames` | control seam と node scheduler |
| content position coordinate | seek 位置、loop start/end、automation/param event position が指す musical/media timeline 上の位置 | project beat-domain input | project tempo map + verified frame base による 1 回だけの conversion |

apply coordinate は再生位置ではない。beat-domain schedule instant は transport jump、loop、pause、resume、restart で実時間 frame と一意に対応しないため public API にしない。absolute engine frame や clock epoch も caller input にしない。caller は次回 window 内の relative offset だけを渡し、epoch/frame の具体値は control surface mirror が所有する。

frame offset は param event の独立した入力ではない。event の content position を conversion した media position が physical call に入ったとき、adapter/ledger が `event_engine_frame - call_start` から導く観測値である。caller-supplied `TransportInfo` や direct frame offset injection は production evidence に使わない。

## Public semantics

### WindowSchedule

`WindowSchedule` は次回に処理される観測 window の head を 0 とする non-negative frame offset である。

```rust
pub struct WindowSchedule {
    pub offset_frames: u32,
}

pub const WINDOW_HEAD: WindowSchedule = WindowSchedule { offset_frames: 0 };
```

有効範囲は `offset_frames < window_frames` に限る。window end は half-open range の外であり clamp しない。`offset_frames == window_frames` を含む out-of-window は typed rejection とする。遠い将来の schedule 予約は本仕様の対象外であり、その場で再要求する。

### Scheduled command

```rust
pub struct ScheduledTransportApplicationCommand {
    pub command: TransportApplicationCommand,
    pub apply: WindowSchedule,
}
```

`TransportApplicationCommand` の payload は現行どおり beat-domain input とする。`Seek`/`SetLoop`/`ClearLoop`/`Play`/`Pause`/`Stop` の target position または loop range は project tempo map と attached surface の verified frame base によって seam 内で 1 回だけ media conversion する。caller は media frame、frame base、tempo revision、engine epoch を合成しない。

### Automation/param batch と plan install

automation evaluation と fast-control batch は、評価位置とは別に install apply instant を持つ。

```rust
pub struct ScheduledAutomationEvaluation {
    pub position: BeatPoint,
    pub install: WindowSchedule,
}

pub struct ScheduledTransportApplicationRequest {
    pub commands: Vec<ScheduledTransportApplicationCommand>,
    pub automation: Option<ScheduledAutomationEvaluation>,
    pub musical_plan_install: Option<WindowSchedule>,
}
```

`musical_plan_install` は project snapshot から production が mint する musical refresh plan の install instant であり、caller 作成の `TransportPlan` ではない。param batch plan、MIDI plan、musical refresh plan は同じ apply coordinate で schedule される。

### 適用結果

1. schedule された command/install は指定 frame で一度だけ適用される。遅れて callback head に丸めない。
2. Exact が certified capability と legal `BlockContract` partition で表現できない場合は成功にしない。RT degraded は明示 consent と degradation evidence を要求し、Offline Exact は fail-closed とする。
3. plan event は containing plan が apply されるまで delivery candidate でない。not-yet-installed plan の event を install staging 直後に `PlanReplaced` としない。
4. stale clock epoch、transport generation、plan generation、capability generation、graph generation、plugin instance/node mismatch の event/command を誤配信しない。
5. queue full、control drain cap、vault full、partial staging、oracle refusal、empty batch、frame-base mismatch、late/overdue control を成功に丸めない。
6. RT callback/hot path は NoAlloc/NoBlock を維持する。conversion、ledger mutation、trace rewrite、report allocation は non-RT control plane に置く。

## deterministic ordering

同じ apply offset に複数の境界がある場合、適用順は次で固定する。

1. transport command。caller batch 内の順序は意味を持つ入力として保存する。
2. musical/param/MIDI plan install。複数ある場合は caller batch 内の順序とし、later install が same-position winner になる。
3. natural loop wrap は staged boundary ではない。upstream scheduler の既存規則どおり、同 frame の apply が先に処理され、wrap は post-apply state で再評価される。

param event 内部の順序は upstream の stable `(position_ticks, source_sequence)` をそのまま使う。同一 position で同一 `ParamId` の複数 event は source order stable、最終値は last-wins とする。same-instant duplicate semantics の全面的な拡張は別 slice とするが、この ordering を覆さない。

## rejection taxonomy

少なくとも次の typed rejection を public evidence に残す。いずれも success、skip、fake pass にしない。

| rejection | 条件 |
| --- | --- |
| `NoControlSurface` | attached control surface がない |
| `NoFrameBase` | verified frame base がない |
| `NoObservedWindow` | engine-reported `ObservedBlock` series から次回 window を導けない |
| `TempoMapCompile` | project tempo map を compile できない |
| `PositionUnrepresentable` | beat-domain position、loop endpoint、automation position を verified frame base の media position で表現できない |
| `InvalidLoopRange` | conversion 後も loop end <= loop start |
| `ScheduleOutOfWindow` | `offset_frames >= window_frames`。window end への clamp はしない |
| `ScheduleWindowUnavailable` | window prediction に必要な restart-aware mirror/epoch が stale または diverged |
| `ScheduleLate` | absolute apply frame が control drain 時点で過去になった。RT側で fail-closed reject する |
| `InactiveGeneration` | surface generation が RT-observed active generation でない |
| `BoundaryRefusal` | `ProcessBoundarySession` oracle が exact/legal partition、consent、budget、generation gate を拒否した |
| `ControlQueueUnavailable` | atomic control group を全部 enqueue/drain できない。部分適用を success しない |
| `VaultExceeded` | upstream plan vault が install clone を保持できない |
| `CapabilityStale` | stamped parameter capability generation が stale |
| `BindingRejected` | instance/node/plugin/capability/graph/frame-base/binding/param mismatch。batch は atomic に拒否される |
| `EmptyBatch` | command、writes、install entries が空 |
| `UnsupportedExactTransport` | pinned capability/transport が exact in-block application を表現できない |
| `DeferralExceeded` | degraded deferral budget内に合法 boundary がない |
| `CorrelationExpired` | revision→generation correlation window から外れ、honest evidence を構成できない |

## backward compatibility

既存 `control_apply_transport` と `TransportApplicationCommand` は残し、すべて `WINDOW_HEAD` に固定する compatibility wrapper とする。既存 API の戻り値・evidence semantic を変えない。arbitrary interior を使う caller だけが `control_apply_transport_scheduled` と `ScheduledTransportApplicationRequest` を使う。既存 due=0 evidence は head-only evidence として継続有効であり、interior row の evidence と混同しない。

## upstream dependency

pinned ruviform `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677` だけでは、次の 3 点を production Exact evidence として保証できない。

1. consumer が観測した epoch/frame pair に基づく absolute due を control message へ渡せない。
2. drain 時点で過去になった apply frame を callback head 適用ではなく fail-closed reject できない。
3. command+install control group の atomic enqueue/drain と caller correlation token を receipt に結び付けられない。

したがって implementation slice は upstream contract diff を前提とする。Synvelis 側で恒久 workaround を作らず、upstream contract が未解決の間は interior positive rows を Pass にしない。詳細な contract sketch は design の upstream dependency 節を正本とする。

## 非スコープ

implementation、test implementation、consumer connection、matrix row verdict の実際の flip、same-window multi-event automation の全面実装、same-plugin simultaneous ordering の全面実装、production scan/registry、state/crash/fault isolation matrix 拡張、GUI-L2/EXT-L3、macOS/Linux runtime、3OS CI、AudioLens cross-consumer、ruviform pin/vendor/`Cargo.lock` 更新、docs index 更新、Issue #127 close。

## 受入観点

後続 implementation slice は、本書の時間座標、rejection taxonomy、ordering、backward compatibility を変更なく public seam に実装する。real ABI evidence への昇格条件は test-spec に従い、upstream contract 未解決、fake-only evidence、direct injection、caller-supplied `TransportInfo` を Pass にしない。
