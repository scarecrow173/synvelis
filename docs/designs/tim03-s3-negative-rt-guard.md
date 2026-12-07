---
id: "DESIGN-s3n127b5u9n3s7h1e2"
type: "design"
status: "approved"
title: "TIM-03 S3 negative rows and RT allocation guard"
created: "2026-12-07"
updated: "2026-12-07"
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
    - "docs/specs/tim03-s3-negative-rt-guard.md"
  implemented-by: []
  depends-on:
    - "docs/designs/tim-03-arbitrary-interior-scheduling.md"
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
    - "docs/test-specs/tim03-s3-negative-rt-guard.md"
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 S3 negative rows and RT allocation guard — Design

## authoritative owner と linearization point

rejection は 5 つの境界に分ける。app seam は public input の conversion と batch 検証、control surface は generation/window/correlation の gate、boundary session は legal partition oracle、upstream node は atomic enqueue と scheduler commit、consumer ledger/trace は attribution を所有する。呼び出し側へ同じ gate を重複して置かない。

| rejection | owner / linearization point | S3 fault 注入と verdict 方針 |
| --- | --- | --- |
| `NoControlSurface` | app seam の surface lookup | production composition 直後・初回 publish 前に呼ぶ。Pass 対象 |
| `NoFrameBase` | app seam の verified frame-base lookup | surface attach 済みだが frame base なしの状態を public production operation だけでは再現できない。surface は plugin-backed processor が無いと attach 自体が空になり、`frame_base=None` と `surface あり` を同時に満たす経路が public API に存在しない。Unsupported |
| `NoObservedWindow` | app seam の `ObservedBlock` series lookup | publish 済み・run 未実施の production composition で呼ぶ。Pass 対象 |
| `TempoMapCompile` | app seam の project tempo-map compile | project controller が tempo map invariant を保持し、public mutation では compile failure を構成できない。`TempoMapData` の不正状態は deserialize 境界でも検証される。Unsupported |
| `PositionUnrepresentable` | beat→media conversion | 表現不能な large beat seek を渡す。Pass 対象 |
| `InvalidLoopRange` | conversion 後の loop validation | conversion 後に loop end <= loop start となる入力を渡す。Pass 対象 |
| `ScheduleOutOfWindow` | app seam / control surface の half-open window gate | `W=100/B=100` と `B>W`。clamp/quantize しないことを確認。Pass 対象 |
| `ScheduleWindowUnavailable` | control surface の absolute frame materialization | restart-aware mirror が観測できない状態、または absolute frame 加算が表現不能な batch。public seam からの到達が限られる場合は direct production surface batch であることを明記する |
| `ScheduleLate` | upstream drain validation (`ApplyInPast`) | drain 前に engine を進め、absolute apply frame を過去にする。callback head への quantize/clamp がないことを receipt/frame で確認。Pass 対象 |
| `InactiveGeneration` | control surface generation gate | RT-observed active generation と異なる generation を提示。Pass 対象 |
| `BoundaryRefusal` | `ProcessBoundarySession` oracle | legal partition を構成できない boundary を staging batch へ入れる。Pass 対象 |
| `ControlQueueUnavailable` | upstream `ScheduledControlError::Full` | bounded control queue (capacity 64) を埋めて atomic enqueue を失敗させる。partial enqueue/partial application 0 を確認。Pass 対象 |
| `VaultExceeded` | upstream group validation | pinned rev の `PLAN_VAULT_CAPACITY=64` を超える install group。group validation が vault 超過を atomic に拒否することを確認する。consumer から capacity を超える install を staging できるかは upstream API の経路依存であり、構成できなければ Unsupported |
| `CapabilityStale` | upstream group validation | stamped parameter capability generation の invalidation は plugin 側 parameter capability mutation と host sync を必要とし、現行 production harness にその制御入口がない。Unsupported |
| `BindingRejected` | control surface binding validation | binding なし target への param install を要求し typed rejection を期待。Pass 対象 |
| `EmptyBatch` | app seam | 空 batch を成功扱いしない。Pass 対象 |
| `UnsupportedExactTransport` | upstream scheduler / capability | pinned capability/transport が exact in-block application を表現できない条件は plugin capability 依存であり、現行 L1 fixture (`test_gain`/`test_instrument`) は exact を support する。unsupported fixture を production composition に登録する経路は harness にない。Unsupported |
| `DeferralExceeded` | process boundary oracle | degraded deferral budget 内に合法 boundary がない request。boundary declaration の budget を production composition で制御できるかに依存し、構成できなければ Unsupported |
| `CorrelationExpired` | consumer PlanInstallLedger bounded window | drain 前に bounded window を超える nonterminal install を prepare し、最古 entry を `Expired` にする。成功/失敗へ帰属しないことを確認。Pass 対象 |

## upstream 契約の根拠

pinned ruviform rev は `437aaa8ab81a23c92915573dcd56c50fbb817899` であり、S3 は pin を変更しない。検証済みの upstream 契約は次のとおり。

- `CONTROL_CHANNEL_CAPACITY=64`、`CTRL_DRAIN_MAX=32`、`PLAN_VAULT_CAPACITY=64`、`SCHEDULED_GROUP_MAX_ITEMS=64`。
- scheduled group は vault/stamp/scheduler mutation の前に bounded whole として prevalidate され、validation failure は batch 全体を拒否する。`VaultExceeded`/`CapabilityStale`/`ParamStampConflict`/`ParamStampOverflow`/`ApplyInPast`/`InvalidEpoch` はこの validation で発生する。
- `PlanVault` は bounded hold-forever store であり、overflow は `false` を返す。RT push は capacity 内で realloc せず、rejection drop は plan destructor を RT path に持ち込まない。
- `InstallPlanError::FrameBaseMismatch` は pre-queue rejection であり、何も push せず counter も bump しない。
- `ProcessOutcomeReport.provenance` は authoritative であり、`Substituted`/`Unobservable` を success と読まない。

## plugin/format 適用範囲

rejection は format-independent な host/control contract が中心だが、production harness は VST3/CLAP 両 format で実行し、未実測 format を暗黙 Pass にしない。`test_instrument` は transport/musical row、`test_gain` は parameter/binding row に意味を持つ。pre-staging rejection では plugin へ到達しないことが正常であり、zero staging/zero delivery を oracle とする。format-independent と判断した行も両 format で実行し、根拠を row に記録する。

## RT guard の測定境界

測定対象は `RtRuntime::process` 内で実行される control queue drain、atomic scheduled group validation/commit、scheduler apply、event dispatch、receipt projection である。control thread 上の group construction、plan minting、queue enqueue、test bookkeeping は測定外である。`ProcessCapability::evaluate` は non-RT oracle であり測定窓に入れない。

guard は既存 `tim03_process_boundary_rt.rs` の fixture を拡張し、warm-up 後に scheduled install を含む control flow を enqueue して `rt.process` を測る。既存 test は plan install を staging 済みで測っているため、S3 では scheduled install の drain/apply が測定窓に入ることを明示する。negative control は child process で意図的 allocation が abort/fail することを確認する既存 test を維持し、guard 対象を scheduled path へ拡張する。

thread ownership は RT caller thread にある。`assert_no_alloc` の forbid counter は thread-local であり、libtest controller thread の bookkeeping は測定外となる。

## evidence schema と row 集計

schema `tim03-arbitrary-interior-scheduling/v1` を additive に使う。各行は rejection kind、fault injection path、linearization point、atomic group identity、correlation token、receipt requested/applied frame、typed rejection、partial application count、delivery count、oracle source、production output hash、duplicate/missing/stale delivery、verdict を持つ。unsupported 行は `unsupported_reason` に API 根拠と残リスクを書く。schema 拡張が必要な場合は additive に限り、意味を test-spec で固定する。

`fake_evidence_promoted`、`partial_staging_observed`、`late_quantization_observed` は全 row で `false` を要求し、いずれかが `true` なら row を Fail とする。

## mise.toml 判断

既存 generic lane は `mise run test synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture` を canonical command として使える。S3 専用 lane 追加は separator 問題の回避を意味変更と混同しやすいため追加しない。generic lane が separator で失敗した場合は InfrastructureFailure として記録し、direct cargo fallback は補助証拠とする。

## 残リスク

- `VaultExceeded`/`CorrelationExpired` の non-vacuous な構成は upstream API 経路に依存し、実装時に実測で確定する。構成できない場合は Pass にせず Unsupported とする。
- `ScheduleWindowUnavailable` を public seam から non-vacuous に誘発するには restart-aware mirror の diverged 状態が必要であり、到達できない場合は direct production surface batch として `public_seam=false` を記録する。
