# TIM-03 S3 negative matrix 証跡

## 実行 shape

- canonical command: `mise run test synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture` → InfrastructureFailure(mise separator 剥がれ、test binary 未起動)。詳細は `separator-disposition.md`。
- artifact semantic evidence(補助証拠 canonical=mise): doubled-separator shape `mise run test synvelis-app --test tim03_l1_scheduled_negative -- -- --ignored --test-threads=1 --nocapture`、exit 0。raw log: `lane-logs/lane27-negative-matrix-doubled-separator.log`。
- artifact generation HEAD: `eb22b37ae46fbaf8727310a72a74e7b1b3575cd0`(rows 内 `synvelis_sha` と一致)。
- runner: 事前に `mise run build synvelis-plugin-test-l1-runner` exit 0。skip/ignored/artifact absent なし(test result: 2 passed, ignored 0)。

## row 集計(format ごと 22 rows)

- pass 12: `no-control-surface`、`no-observed-window`、`position-unrepresentable`、`invalid-loop-range`、`schedule-window-end-W100-B100`、`invalid-out-of-window-W100-B101`、`empty-batch`、`conflicting-representations`、`group-too-large`、`inactive-generation`、`queue-full`、`schedule-late-W100-B1`
- unsupported 5: `no-frame-base`、`tempo-map-compile`、`schedule-window-unavailable`、`capability-stale`、`unsupported-exact-transport`(各行に API 上の根拠を記録)
- notrun 5: `boundary-refusal`、`vault-exceeded`、`binding-rejected`、`deferral-exceeded`、`correlation-expired`(injection 設計済み・実装未了。Pass にしない)

## taxonomy coverage(19 類)

| rejection | verdict | row key |
| --- | --- | --- |
| NoControlSurface | Pass | no-control-surface-W100 |
| NoFrameBase | Unsupported | no-frame-base-W100 |
| NoObservedWindow | Pass | no-observed-window-W100 |
| TempoMapCompile | Unsupported | tempo-map-compile-W100 |
| PositionUnrepresentable | Pass | position-unrepresentable-W100 |
| InvalidLoopRange | Pass | invalid-loop-range-W100 |
| ScheduleOutOfWindow | Pass | schedule-window-end-W100-B100 / invalid-out-of-window-W100-B101 |
| ScheduleWindowUnavailable | Unsupported | schedule-window-unavailable-W100 |
| ScheduleLate | Pass | schedule-late-W100-B1 |
| InactiveGeneration | Pass | inactive-generation-W100 |
| BoundaryRefusal | NotRun | boundary-refusal-W100 |
| ControlQueueUnavailable | Pass | queue-full-W100 |
| VaultExceeded | NotRun | vault-exceeded-W100 |
| CapabilityStale | Unsupported | capability-stale-W100 |
| BindingRejected | NotRun | binding-rejected-W100 |
| EmptyBatch | Pass | empty-batch-W100 |
| UnsupportedExactTransport | Unsupported | unsupported-exact-transport-W100 |
| DeferralExceeded | NotRun | deferral-exceeded-W100 |
| CorrelationExpired | NotRun | correlation-expired-W100 |

補助 row: `conflicting-representations`、`group-too-large`(atomic group 容量超過)も Pass。`group-too-large` は `ControlQueueUnavailable` ではなく `ScheduledControlError::TooLarge` であり区別している。

## false flags

全 row で `fake_evidence_promoted=false`、`partial_staging_observed=false`、`late_quantization_observed=false` を確認(python で全行走査済み)。`schedule-late` では callback head への quantize/clamp がないことを receipt の applied_frame 非存在で確認している。

## W=100/B=100 window end

`schedule-window-end-W100-B100` は `offset_frames == window_frames` が half-open window の外として typed rejection になり、clamp/quantize されないことを示す Pass negative row である。

## 残リスク

- NotRun 5 行は injection 経路を design に記録したが実装が間に合わなかった。後続 slice での実装候補。
- Unsupported 5 行のうち `schedule-window-unavailable` は upstream seam の checked_add 到達不能性に依存するため、restart-aware mirror divergence の harness 制御が今後追加されれば Pass 化できる。
