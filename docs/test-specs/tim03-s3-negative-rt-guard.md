---
id: "TESTSPEC-s3n127c6v0p4t8i2f3"
type: "test-spec"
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
  implements: []
  implemented-by: []
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies:
    - "docs/specs/tim03-s3-negative-rt-guard.md"
    - "docs/designs/tim03-s3-negative-rt-guard.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-03 S3 negative rows and RT allocation guard — Test Spec

## verdict 規則

`Pass` は artifact-dependent test が実走し、typed rejection と zero partial application/zero delivery、または必要な receipt attribution を独立 oracle で確認した行だけに使う。skip、ignored、artifact absent、timeout、inconclusive、direct-only、fake-only は Pass にしない。注入不能な行は `Unsupported` とし、API 根拠を row へ残す。実行しなかった行は `NotRun` とする。

## negative matrix

matrix は VST3/CLAP、window `W=100` を canonical とし、`ScheduleOutOfWindow` に `B=100` (window end) と `B>W` を含める。row key は `s3-<rejection>-<format>-W100` 系とする。direct production surface batch を使う行は `public_seam=false` を記録する。

各行は少なくとも次を検査する。

- typed rejection が期待する owner/linearization point で返る。
- pre-staging rejection では staging evidence、receipt、delivery が 0 である。
- atomic group 失敗では partial enqueue/partial application が 0 である。
- `ScheduleLate` は `ApplyInPast` 系 typed rejection が返り、callback head へ quantize/clamp されない。
- `CorrelationExpired` は ledger lifecycle が `Expired` となり、成功/失敗へ帰属されない。
- `fake_evidence_promoted=false`、`partial_staging_observed=false`、`late_quantization_observed=false`。

## row inventory と期待 verdict

| row | 期待 verdict | 備考 |
| --- | --- | --- |
| `NoControlSurface` | Pass | publish 前 production composition |
| `NoFrameBase` | Unsupported | public API に構成経路なし(design §owner 表) |
| `NoObservedWindow` | Pass | publish 済み run 未実施 |
| `TempoMapCompile` | Unsupported | public mutation で compile failure 不可 |
| `PositionUnrepresentable` | Pass | large beat seek |
| `InvalidLoopRange` | Pass | end <= start |
| `ScheduleOutOfWindow` | Pass | `W=100/B=100` を含む |
| `ScheduleWindowUnavailable` | Pass または Unsupported | 到達経路を実測で確定 |
| `ScheduleLate` | Pass | drain race 後の `ApplyInPast` |
| `InactiveGeneration` | Pass | stale generation 提示 |
| `BoundaryRefusal` | Pass | illegal partition oracle |
| `ControlQueueUnavailable` | Pass | queue capacity 枯渇、atomic 失敗 |
| `VaultExceeded` | Pass または Unsupported | vault capacity 超過の構成可否を実測 |
| `CapabilityStale` | Unsupported | invalidation 入口なし |
| `BindingRejected` | Pass | unbound target への install |
| `EmptyBatch` | Pass | 空 batch |
| `UnsupportedExactTransport` | Unsupported | exact 非対応 fixture を production composition に登録する経路なし |
| `DeferralExceeded` | Pass または Unsupported | budget 制御可否を実測 |
| `CorrelationExpired` | Pass または Unsupported | bounded window 超過の構成可否を実測 |

実測の結果、期待 verdict と異なった場合はその理由を evidence と PR 本文へ記録する。Unsupported/NotRun を Pass に読み替えない。

## RT allocation guard

`mise run test-rt` が拾う `rt_` prefix test で、warm 後の `RtRuntime::process` 内 allocation/deallocation/reallocation 0 を thread-local oracle で測る。対象は scheduled install の drain/apply/receipt projection を含む RT callback である。negative control child process が意図的 allocation で失敗することを確認する。測定外は control thread staging、plan minting、test bookkeeping、libtest controller thread である。

## canonical lane

canonical command は `mise run test synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture` とする。runner artifact は先に `mise run build synvelis-plugin-test-l1-runner` で build する。skip/ignored/artifact absent を Pass にしない。generic lane が mise separator 問題で失敗した場合は InfrastructureFailure として記録し、direct cargo fallback は補助証拠(canonical = mise)と明記する。
