---
id: "DESIGN-aiD127pW6Ln3KrTzVmXz"
type: "design"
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
  implements:
    - "docs/specs/tim-03-arbitrary-interior-scheduling.md"
  implemented-by: []
  depends-on:
    - "docs/designs/tim-03-frame-boundary-matrix.md"
    - "docs/designs/tim-03-transport-application.md"
    - "docs/designs/tim-03-automation-frame-matrix.md"
    - "docs/designs/tim-03-production-musical-transport.md"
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

# TIM-03 arbitrary interior scheduling — Design

## 設計判断の要約

採用案は次の 4 点である。

1. public apply time は次回観測 window head からの `WindowSchedule` とする。beat-domain input は command/event の content position に限定し、seam 内で 1 回だけ media conversion する。
2. 既存 `control_apply_transport` は head-only compatibility wrapper として残し、interior 対応は additive API `control_apply_transport_scheduled` に置く。
3. future plan install は「install lifecycle」と「event delivery lifecycle」を分ける。not-yet-applied plan の event は `Prepared` であり、install staging 直後に `PlanReplaced` にしない。
4. production Exact evidence に必要な absolute-due/fail-closed-late/atomic-control-group/correlation-token は pinned ruviform に存在しない。Synvelis 側恒久 workaround を設計せず、upstream contract diff を implementation slice の前提 dependency とする。

## 現行契約からの制約

- `SessionRoutingEngine::control_apply_transport` は conversion 済み command を `(command, 0)` に固定し、`boundary_stage_window` へ渡す。window は engine cursor ではなく直近の成功 `ObservedBlock` series から導く。
- `ProcessBoundarySession::stage_window` は command dues から `BoundaryPoint` を導き、oracle 後に `control.request(cmd, due)` する。`stage_plan` は任意 `due_frames` を oracle できる。一方、`dispatch_params`/`dispatch_midi` は install head 前提である。
- `ParamDispatch::dispatch` は `Play` と plan install を due 0 で push し、成功時に旧 entries を `PlanReplaced`、新 entries を `Scheduled` と記録する。これは head-install immediate delivery の ledger semantics であり、future install を表さない。
- `DispatchTraceAdapter` は node report channel の single drain owner で、receipt を先に処理し、ledger observation を revision→generation correlation window 経由で trace へ投影する。correlation 切れは generation を捏造せず `Expired` とする。
- pinned ruviform scheduler は due 順 stable pending insertion、same-due FIFO、apply/loop-wrap tie で apply 優先後に wrap 再評価、half-open span、plan/transport generation matching、stable `(position_ticks, source_sequence)` event ordering を持つ。
- pinned `PluginNodeControl::request/install_plan` は node cursor 基準 `due_frames` を受け、callback head drain で absolute due に変換する。control queue は bounded、drain は callback ごとに上限 32、plan vault は bounded、report channel も bounded である。

これらの事実から、consumer 側だけで public seam を additive に拡張しても、window race 下の Exact、control batch atomicity、command-level receipt correlation を保証できない。

## Design question 1: public scheduling time representation

### 採用案

apply instant の canonical representation は `WindowSchedule` とする。content position の canonical input は `BeatPoint` / beat-domain loop range とし、media conversion の唯一の owner を app-level transport application seam に置く。

```rust
pub struct WindowSchedule {
    pub offset_frames: u32,
}

pub const WINDOW_HEAD: WindowSchedule = WindowSchedule { offset_frames: 0 };

pub struct ScheduledTransportApplicationCommand {
    pub command: TransportApplicationCommand,
    pub apply: WindowSchedule,
}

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

`control_apply_transport_scheduled` sketch:

```rust
impl SessionRoutingEngine {
    pub fn control_apply_transport_scheduled(
        &self,
        project: &Project,
        processor: ProcessorId,
        request: &ScheduledTransportApplicationRequest,
    ) -> Result<ScheduledTransportApplicationReport, ScheduledTransportApplicationError>;

    pub fn control_apply_transport(
        &self,
        project: &Project,
        processor: ProcessorId,
        commands: &[TransportApplicationCommand],
        automation_position: Option<BeatPoint>,
    ) -> Result<TransportApplicationReport, TransportApplicationError>;
}
```

後者は全要素を `WINDOW_HEAD` に写す薄い wrapper にする。`TransportApplicationReport` は既存 head-only evidence のまま維持し、新しい report には少なくとも次を持たせる。

```rust
pub struct ScheduledTransportApplicationReport {
    pub processor: ProcessorId,
    pub generation: u64,
    pub window_start_frame: u64,
    pub window_frames: u32,
    pub frame_base: TimeBase,
    pub tempo_revision: u64,
    pub conversions: Vec<TransportConversionEvidence>,
    pub loop_wraps: Vec<BoundaryPoint>,
    pub commands: Vec<ScheduledCommandEvidence>,
    pub musical_plan_install: Option<ScheduledPlanInstallEvidence>,
    pub automation_tick: Option<ScheduledAutomationEvidence>,
    pub boundary_plan: BoundaryAuthorization,
}

pub struct ScheduledCommandEvidence {
    pub schedule: WindowSchedule,
    pub absolute_apply: EngineFrame,
    pub command: TransportCommand,
    pub correlation: ScheduleCorrelationToken,
}
```

`absolute_apply` は caller input ではなく evidence output である。caller へ公開してもよいが、次回入力へ再利用させない。次回 window は観測ごとに再導出する。

### 変換と validation の所有権

1. project tempo map compile と verified frame base で beat→media conversion を 1 回だけ行う。
2. 直近の成功 `ObservedBlock` series から next window head/frame count を導く。
3. 全 schedule が `offset_frames < window_frames` であることを検査する。
4. surface mirror の restart-aware clock epoch と predicted node cursor head から `absolute_apply = EngineFrame(epoch, window_start + offset)` を計算する。
5. command payload の position conversion、loop range validation、loop wrap derivation、boundary oracle、control staging をこの順で行う。

同じ instant の重複 conversion は call 内 cache で一度だけにする。rounding/quantization は導入しない。beat→media conversion が整数 media position を返せない場合は `PositionUnrepresentable` で拒否する。

### 却下した選択肢

| 選択肢 | 却下理由 |
| --- | --- |
| absolute engine frame を public input にする | clock epoch、restart、node cursor、window prediction を caller へ漏らし、誤用時に stale delivery を防げない |
| beat-domain schedule instant にする | beat position は timeline 位置であって実時間 apply instant ではない。seek/loop/pause/restart で一意に対応しない |
| window-relative offset と absolute frame の複数入力を許す | 表現ドリフトと rounding/epoch mismatch が起きる。canonical representation を 1 つにする必要がある |
| caller が param frame offset を直接渡す | physical partition と actual `call_start` を caller が知らない。frame offset は plan position × emitted span × physical call の観測結果である |

## Design question 2: future plan-install ledger/trace/receipt semantics

### 2 層 lifecycle

install 自体と plan 内 event delivery を分ける。

```rust
pub enum PlanInstallStage {
    Prepared,       // validated/minted, not yet accepted into control transport
    Queued,         // atomic control group accepted, not yet scheduler-staged
    Scheduled,      // scheduler accepted as pending future apply
    Applied,        // receipt proves apply at absolute frame
    Rejected { reason: InstallRejectReason },
}

pub enum PlanEventStage {
    Prepared,       // containing plan is not live yet
    Scheduled,      // containing plan is live/applied and event waits for position
    Dispatched { call_start: EngineFrame, frame_offset: u32 },
    Dropped { reason: PlanEventDropReason },
    Reported,
    Unavailable,
}
```

`Expired` は lifecycle の成功/失敗ではなく、bounded correlation window から外れて honest attribution を構成できない trace state とする。`Superseded` は event drop reason ではなく install relation とする。後続 plan が apply された時点で、まだ未配送だった旧 generation event は `Dropped { reason: PlanReplaced }` に遷移する。upstream 語彙との互換のため public trace reason は `PlanReplaced` を使い、`Superseded` は説明上の関係名に留める。

### upstream `DispatchStage` との mapping

| 本設計 | upstream/現行 projection | mapping rule |
| --- | --- | --- |
| `Prepared` | upstream ledger では `Scheduled` に見える場合がある | containing install receipt が `Applied` になるまで public trace は `Prepared` とする |
| `Scheduled` | `DispatchStage::Scheduled` | containing plan generation が live/applied と receipt で確認できた場合だけ公開する |
| `Dispatched` | `DispatchStage::Dispatched` | `event_engine_frame` が physical call に入った投影。plugin acknowledgement ではない |
| `Dropped` | `DispatchStage::Dropped` | upstream reason を語彙保持で bridge する |
| `Reported` | `DispatchStage::Reported` | 実 plugin→host report channel がある場合のみ |
| `Unavailable` | `DispatchStage::Unavailable` | report channel がない honest terminal |

この mapping を実現するため、`ParamDispatch` の外側に consumer-owned `PlanInstallLedger` を置く。upstream ledger 自体を semantic 正本にしない。upstream ledger は event projection の材料であり、install lifecycle は receipt correlation を別途持つ。

### replacement rule

future install A が未適用の間に future install B が stage されても、A の entries を即時 `PlanReplaced` にしない。upstream scheduler は pending install を FIFO/stable order で保持し、A/B 両方を apply し得るためである。正しい規則は次である。

1. A の install receipt `Applied` を観測するまで A entries は `Prepared`。
2. A が apply されると A entries は `Scheduled`。
3. B が apply されると、B が live plan になる。A generation の未配送 entries は `Dropped(PlanReplaced)`。
4. A/B が同じ apply frameなら staged order で A→B と適用し、A entries は delivery opportunity がないため `Dropped(PlanReplaced)`。B entries は post-apply state で delivery candidate になる。
5. A が rejection/late/vault/stamp failure で apply されなければ、A entries は `Dropped` にし、B への因果を捏造しない。

### receipt correlation

plan install correlation key は monotonic `PlanGeneration` とする。同一 generation の異なる plan は upstream が collision reject するため、generation を偽造しない限り一意である。同一 `Arc` reinstall は upstream で benign no-op になり得るため、consumer は explicit reinstall を public API に出さず、musical refresh/content change のみ install evidence にする。

transport command correlation には caller-supplied token が必要である。現行 pinned receipt は scheduler-local `CommandId` を返すが、non-RT staging 時にその ID を consumer が予測できない。したがって upstream contract diff として `ScheduleCorrelationToken` を control envelope から receipt へ echo する。token は node/restart epoch ごとに monotonic とし、trace history の bounded correlation window で管理する。

### trace rewrite

prepared evidence は control queue acceptance 前に確定しない。順序は次に固定する。

1. validation/mint 成功で in-memory `Prepared` を作る。
2. atomic control group acceptance 成功後にだけ trace prepared evidence と revision→generation mapping を記録する。
3. scheduler receipt `Pending`/`Applied`/`Rejected` を drain し、install lifecycle を進める。
4. physical call observation で event projection を記録する。
5. replacement、drop、expiry は receipt/observationに基づいて rewrite する。

queue acceptance failure、oracle failure、inactive generation、partial staging のいずれかで prepared evidence を成功済み delivery として残さない。

## Design question 3: generation/provenance-gated due-aware staging

### authoritative gate と責務

| 層 | input | output | 所有する invariant | 検査する generation/provenance |
| --- | --- | --- | --- | --- |
| `SessionRoutingEngine` | public beat-domain request、project、ObservedBlock series | conversion evidence、window prediction、scheduled public report skeleton | conversion唯一所有者、window relative validation | project/tempo revision、surface/frame base presence |
| `RoutingControlDispatch` | converted commands/installs、active generation、surface mirror | gated atomic control group、mirror staging evidence | authoritative generation/provenance gate、absolute apply materialization | surface generation、RT active generation、clock epoch divergence、frame base |
| `ProcessBoundarySession` | predicted window、boundary dues、policy/consent/budget | `ProcessBoundaryPlan`/oracle refusal | legal partition、Exact/Degraded policy、post-restart explicit staging | `PrecisionProvenance`、freshness、staged/scheduled collision |
| `PluginBindingSession` | bound target batch、pinned bindings | validated batch | batch atomic pin validation、wrong-target guard | instance/node/plugin/capability/graph/frame base/binding defunct/param mismatch |
| `ParamDispatch` | validated writes/musical source/schedule | minted plan、install lifecycle、ledger records | plan identity/content、param event ordering input、report drain projection | plan generation、transport generation binding、host parameter authority |
| `DispatchTraceAdapter` | ledger observations、receipts、span/call window | trace slots/history/metrics | single drain owner、correlation、no fabricated evidence | revision→generation、transport generation、clock epoch、loop occurrence |
| upstream `PluginNode`/scheduler | atomic control group | spans/receipts/faults | RT NoAlloc/NoBlock、FIFO/due application、span legality | clock epoch、plan generation、transport generation、capability stamp |

gate を複製しない。pin validation は `PluginBindingSession`、boundary legality は `ProcessBoundarySession`、surface/generation authority は `RoutingControlDispatch`、receipt/trace correlation は `DispatchTraceAdapter` を authoritative とする。他層は typed error を透過し、独自の compensation で成功化しない。

### due-aware API sketch

`RoutingControlDispatch` には atomic schedule seam を追加する。

```rust
pub struct ScheduledControlBatch {
    pub processor: ProcessorId,
    pub window: PredictedWindow,
    pub commands: Vec<(TransportCommand, WindowSchedule)>,
    pub plan_installs: Vec<ScheduledPlanInstall>,
    pub correlation_batch: ScheduleCorrelationBatch,
}

pub struct ScheduledPlanInstall {
    pub kind: ScheduledPlanKind,
    pub apply: WindowSchedule,
    pub correlation: ScheduleCorrelationToken,
}

pub enum ScheduledPlanKind {
    MusicalRefresh,
    AutomationParamBatch,
    MidiPlan,
    ExplicitClear,
}
```

`ProcessBoundarySession` の param/MIDI staging は install schedule を受ける。

```rust
impl ProcessBoundarySession {
    pub fn dispatch_params_scheduled(
        &self,
        dispatch: &mut ParamDispatch,
        provenance: &PrecisionProvenance,
        writes: &[(ParameterTargetId, TimedParamEvent)],
        install: WindowSchedule,
    ) -> Result<Arc<TransportPlan<EventKind>>, BoundarySessionError>;

    pub fn dispatch_midi_scheduled(
        &self,
        dispatch: &mut ParamDispatch,
        provenance: &PrecisionProvenance,
        events: &[(i64, MidiEvent)],
        install: WindowSchedule,
    ) -> Result<Arc<TransportPlan<EventKind>>, BoundarySessionError>;
}
```

`PluginBindingSession::dispatch` は batch pin validation owner のままとし、schedule を validate しない。schedule validationは boundary/window ownerが行う。新しい呼び出し形は validated batch と install schedule を組にして `ParamDispatch` へ渡すが、validation order は現行どおり全件検査後にのみ stagingする。

### generation/provenance gate 表

| mismatch | transport command | plan install | param event | 結果 |
| --- | --- | --- | --- | --- |
| surface generation != attached | staging不可 | staging不可 | staging不可 | `GenerationGated` |
| surface generation != RT active | staging不可 | staging不可 | staging不可 | `InactiveGeneration` |
| clock epoch diverged/restarted | explicit post-restart stagingまで不可 | 同左 | 同左 | `ClockEpochDiverged`/freshness required |
| clock epoch mismatch at scheduler | reject/drop | reject/drop | event non-match | stale rejection、success化しない |
| transport generation mismatch | command自体はgeneration更新後に適用 | installは後続contextで適用 | event binding mismatch | event non-delivery/drop |
| plan generation mismatch | 対象外 | install/receipt correlationで識別 | event non-match | non-delivery/drop |
| capability generation stale | 対象外 | stamped param install拒否/失格 | param event失格 | `CapabilityStale`/drop |
| graph generation mismatch | surface gate | surface gate | binding validation fail | typed rejection |
| instance/node/plugin mismatch | surface gate | surface gate | binding validation fail | typed rejection |
| frame-base mismatch | conversion/staging拒否 | install拒否 | batch拒否 | `FrameBaseMismatch` |

### RT/non-RT 境界

non-RT plane は conversion、prediction、validation、mint、ledger mutation、trace rewrite、report allocationを行う。RT callbackは control drain、scheduler application、span partition、event merge、plugin processだけを行い、upstream の NoAlloc/NoBlock 契約を緩めない。consumer は RT callback内で `ProcessBoundarySession` oracle を再評価しない。

## queue-full/partial staging の倒れ方

atomic staging を採用する。理由は、command+install の一部だけが queue に残ると、成功 report ではなくても実 plugin state が変わり、rollback 自体が別の誤配信になるからである。

必要な atomicity は enqueue だけでなく callback drain も含む。現行 drain cap 32 で batch が callback 境界をまたぐと、後続 message の due 基準 window が変わる。したがって upstream contract diff の `ScheduledControlGroup` は、1 group が同一 callback で drain できることを保証し、できない場合は enqueue 時点で全件拒否する。group 長上限、vault容量、stamp validation、queue残量を事前に型付きで報告する。

`ProcessBoundarySession` は oracle 成功後でなければ upstream へ push しない。push 失敗時は mirror/ledger/trace を成功状態へ進めない。部分 push が upstream 契約上起きないことを precondition とし、万が一 upstream が partial fault を返した場合は batch 全体を `ControlQueueUnavailable` とし、どの entry が観測不可能かを hidden にしない。

## deterministic same-window ordering

control group 内の canonical serialization は次とする。

1. transport commands を caller batch order で並べる。
2. plan installs を caller batch orderで並べる。
3. staging mirror と upstream enqueue はこの serialization をそのまま使う。

same due では upstream stable insertion/FIFO により serialization order が適用順になる。natural loop wrap と同 frame では upstream が apply を先に処理し、wrap を post-apply state で再評価する。複数 install が同じ due にある場合、後の install が最終 live plan である。param events は plan内部で stable `(position_ticks, source_sequence)` を保持し、frame offset は span/call projectionで決まる。

この ordering を変える最適化、due順ソートでの caller order 破壊、queue drain時の再優先度付けは禁止する。public caller が Seek→SetLoop の順を意味入力として使えることが必要である。

## upstream contract diff

implementation slice が必要とする最小 upstream contract は次のとおり。型名は提案であり、semantic を満たせば命名は upstream に委ねる。

```rust
pub struct ScheduleCorrelationToken(pub u64);

pub enum ScheduledControlItem {
    Transport {
        command: TransportCommand,
        apply_at: EngineFrame,
        correlation: ScheduleCorrelationToken,
    },
    InstallPlan {
        plan: Arc<TransportPlan<EventKind>>,
        apply_at: EngineFrame,
        correlation: ScheduleCorrelationToken,
    },
    InstallPlanStamped {
        plan: Arc<TransportPlan<EventKind>>,
        apply_at: EngineFrame,
        capability_generation: CapabilityGeneration,
        correlation: ScheduleCorrelationToken,
    },
}

pub enum ControlGroupError {
    Full,
    TooLarge { len: usize, max: usize },
    InvalidEpoch { expected: ClockEpochId, actual: ClockEpochId },
    ApplyInPast { item: usize, apply_at: EngineFrame, callback_start: EngineFrame },
    VaultExceeded { item: usize },
    FrameBaseMismatch { item: usize },
    CapabilityStale { item: usize },
}
```

要求 semantics:

1. `apply_at` は absolute engine frame + clock epochである。relative `due_frames` に変換しない。
2. drain callback head 時点で `apply_at < callback_start` の item は fail-closed reject とし、head へ quantize しない。`apply_at` が未来ならその frame で scheduler pending へ入る。
3. group は all-or-nothing enqueue かつ同一 callbackで FIFO drain される。drain capで分割されない。成立しない場合は何も enqueue せず typed errorを返す。
4. receipt/fault は `ScheduleCorrelationToken` を echo する。少なくとも transport command receipt、install receipt、late rejection、vault/stamp failureを区別できる。
5. RT hot path の NoAlloc/NoBlock を維持する。group buffer は bounded/prepallocated である。

pinned rev だけで実装可能な部分は、due-aware oracle、stable ordering、generation matching、span partitioning、receipt drainである。不足は上記 contract に限定する。upstream未解決のまま consumer 側で relative due race を許容する実装を Exact evidence に昇格させない。

## Design question 4: frame/boundary matrix rows の昇格

implementation後の intended matrix を次に固定する。`W=100` の `B=100` は valid cellへ clamp せず invalid negative のままとする。

| row family | W/B | implementation後の expected status | 理由 |
| --- | --- | --- | --- |
| seek-single | B=0 | positive real ABI | 現行 head seamの後方互換。独立 click/event oracleで確認 |
| seek-single | B=1/100/last（valid） | positive real ABI | scheduled apply frameで transport generation/position が変わることを実 instrument で観測 |
| tempo-plan-install | B=0 | positive real ABI | musical refreshが head installとして plan-owned tempo sourceを届ける |
| tempo-plan-install | B=1/100/last（valid） | positive real ABI | future install boundary以降だけ新 tempo revision/sourceを観測 |
| param-arbitrary-frame-offset | B=0/1/100/last（valid） | positive real ABI | event positionが exact physical frameへ投影され、`test_gain`/`test_instrument` lawと一致 |
| natural-loop-wrap | 全W | positive real ABI | 既存どおり transport geometry 由来。interior command schedulingで偽装しない |
| invalid-out-of-window | W=100/B=100等 | typed invalid negative | out-of-windowをclampしない |
| upstream-contract-missing | 任意 | Unsupported | upstream diff未解決の間は interior positive をPassにしない |

昇格条件は test-specで machine-readable row keys まで定義する。ここでの設計上の oracle owner は、independent law（locked fixture law + project/transport geometry）と production output cross-check を分ける。production report、runner自身の期待値、plugin reported値を independent expectation に使わない。

## 残リスクと open dependency

- upstream contract diff は外部 dependency であり、本 design だけでは implementation slice を開始できない。blocked dependency として明示する。
- control cadence と audio callbackの本質的 race は absolute due + late reject で fail-closed になるが、race が頻発すると interior scheduling の可用性は低下する。これは精度を犠牲にしない正当な倒れ方である。
- mirror の epoch/frame prediction が restart race で stale になった場合、upstream epoch mismatch/late rejectが必要である。consumer は prediction success を証拠とみなさない。
- multiple processors の同時 scheduling は本 design の対象外ではないが、nodeごとの cursor/epochが独立なので batch atomicity は processor 単位とする。cross-processor synchronization は別設計が必要である。
- same-instant duplicate param semantics は stable ordering範囲に限定する。UI/edit modelの coalescing/duplicate policy は別 sliceで決める。
