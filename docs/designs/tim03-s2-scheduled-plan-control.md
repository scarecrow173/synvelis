---
id: "DESIGN-aiD127s2Tm03PlanCtl"
type: "design"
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
  implements:
    - "docs/specs/tim03-s2-scheduled-plan-control.md"
  implemented-by: []
  depends-on:
    - "docs/designs/tim-03-arbitrary-interior-scheduling.md"
    - "docs/designs/tim03-s1-scheduled-transport-command.md"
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

# TIM-03 S2 scheduled plan control — Design

## 分解境界

commands-only scheduled transport seam は S1（merged PR #889）が所有する。S2 は `PlanInstallLedger` と params/MIDI/musical scheduled install を実装する。negative rows と RT allocation guard の明示化は S3 とし、S2 の scope に入れない。S1 が fixed した legacy compatibility、report shape、evidence semantics は変更しない。

## 型と linearization point

`ScheduledControlBatchItem` は `Transport`、`Automation`、`MusicalPlanInstall`、`MidiPlanInstall` を持つ additive な enum とする。caller batch order は enum の Vec 順そのものであり、serialization で並べ替えない。app public API は `ScheduledTransportApplicationRequest` を拡張し、commands、optional automation、optional musical install、MIDI install intentを production conversion 済みの item へ正規化する。

linearization point は次の 2 段に分ける。

1. validation/mint 成功で in-memory `Prepared` evidence を作る。この時点では upstream queue、live composition、ledger、trace を進めない。
2. boundary oracle 成功後の atomic control group enqueue 成功で `Queued` に進める。upstream commit report で `Scheduled`、correlation echo を持つ scheduler receiptで `Applied`/`Rejected` に進める。

現行 `sync_musical_transport` の immediate due=0 install を scheduled install の成功とみなさない。scheduled musical installでは、project から compile した musical sourceを mint 対象に反映し、future plan を atomic group へ入れる。未接続の入口は typed rejection に倒し、silent immediate pre-apply、二重 install、default tempo/PPQN fallback を行わない。legacy immediate refresh API 自体は残す。

## PlanInstallLedger

`PlanInstallLedger` は `ParamDispatch` の内側に置く consumer-owned ledger とする。upstream `ParamDispatchLedger` は event projection の材料にとどめ、install lifecycle の正本にしない。ledger key は correlation tokenであり、kind、plan generation、minted plan、capability stamp、state、receipt evidenceを保持する。bounded correlation window は 64 entries とし、window から外れた未終了 entry は `Expired` として残る。token reuse をしないため、通常運用で同 token collision は起きない。

event lifecycle は upstream ledger と consumer install ledgerの両方から構成する。mint 成功時は plan内 event を `Prepared` として記録するが、upstream ledgerには登録しない。install apply receiptを受けた時点で初めて `record_plan` し、event を `Scheduled` にする。後続 install applyでは、その時点で未配送の先行 generation entriesだけを `Dropped(PlanReplaced)` にする。これにより future install Aを stagingした時点で A entriesを `PlanReplaced` にしない。

## composition truthと observation truth

same-due の複数 installでは、後続 planが先行 planの内容を置き換える。したがって batch内で後続 planを mintするときは、先行 mint済み compositionを入力にする必要がある。一方、物理 observation は applyまで従来 live planで行わなければならない。この 2 つの truthを混同しないため、`ParamDispatch` は composition mint用の newest planと、observation projection用の live planを分ける。legacy immediate installでは両者が同時に進む。scheduled installでは enqueue後に newest compositionだけを進め、correlated apply receiptで observation/live planと event ledgerを進める。

## stamped/unstamped install

automation parameter batchは、capability-gated parameter eventを含む場合に `InstallPlanStamped` を使う。stampは `ParamTargetTable::validate_plan` が返す capability generationとし、ownerは既存の binding/capability validationである。musical refreshと MIDI-only reinstallは新規 parameter writeを導入しないため unstamped `InstallPlan` を使える。ただし preserved parameter eventを含む場合は、mint時に既存 tokenで plan validationを行い、capability generationが得られたなら stamped installを選ぶ。これにより stampを省略したために stale capabilityを見落とす経路を作らない。

## conversion/validation/gateの責務

app-level `control_apply_transport_scheduled` は project tempo map compileと verified frame baseで beat-domain payloadを 1 回だけ conversionする。`RoutingControlDispatch` は generation/provenance gate、absolute apply materialization、correlation mintを所有する。`ProcessBoundarySession` は window/boundary oracleと upstream atomic group enqueueだけを所有し、pin validationや musical compileを複製しない。`PluginBindingSession` は batch pin validation ownerのままとし、schedule validationを行わない。`DispatchTraceAdapter` は single drain ownerとして receipt、observation、trace rewrite、revision→generation correlationを所有する。

## trace rewrite

trace rewrite の順序は次に固定する。

1. validation/mint成功で in-memory `Prepared` を作る。
2. atomic control group acceptance成功後に prepared evidenceと revision→generation mappingを記録する。
3. scheduler receipt `Pending`/`Applied`/`Rejected` を drainし、install lifecycleを進める。
4. physical call observationで event projectionを記録する。
5. replacement、drop、expiryを receipt/observationベースで rewriteする。

queue acceptance failure、oracle failure、inactive generation、partial stagingで成功済み evidenceを残さない。`ScheduledControlAccepted` は validation/commit evidenceであり、per-item applyではない。applyは correlation echoを持つ receiptで判断する。

## correlation identity

token mint ownerは `RoutingControlDispatch` とする。node surface内で monotonic/non-zero counterを使い、transport commandと plan installで同一 counterから採番する。これにより kindをまたぐ collisionを structurally に防ぐ。node/restartで counterを巻き戻さず、upstreamには opaque tokenとして渡す。counter枯渇は fail-closed `CorrelationExhausted` とする。bounded correlation windowのexpiryは `Expired` であり、成功/失敗へ補正しない。

## receipt frame identity

pinned upstream `437aaa8a` の receiptは `requested_frame` と `applied_frame` を epoch-scoped `EngineFrame` として保持する。consumer evidenceは `requested_frame`、`applied_frame`、`clock_epoch`、receipt generationを別々に記録し、frame数値から epochを推測しない。receiptが correlationを echoしない場合は scheduled itemへ帰属させない。

## tiny-edge PCM limitation

`B=1`/`B=W-1` の positive sub-`max_frames` split tiny-edge PCM cellsは upstream documented limitation（rf#1206）として VST3/CLAP共通で Unsupportedに分類する。receipt exactnessや process-length exactnessを click oracle Passの代替へ読み替えない。

## RT/non-RT境界

conversion、automation evaluation、plan mint、ledger mutation、trace rewrite、report allocationは non-RT control planeに置く。RT callback内で新たな allocation/blocking/`ProcessBoundarySession` oracle再評価を行わない。atomic group payloadは upstream bounded/prepallocated contractに従い、consumer側で無界 Vec依存の RT pathを追加しない。
