# TIM-03 S3 negative matrix 証跡

## 実行 shape

- canonical command: `mise run test synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture` → InfrastructureFailure(mise separator 剥がれ、test binary 未起動)。詳細は `separator-disposition.md`。
- artifact semantic evidence(補助証拠): direct cargo shape `cargo test --locked -p synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture`、exit 0。raw log: `lane-logs/lane27-negative-matrix-aux.log`(round-6 measurement HEAD `443b10cd` で実行)。mise canonical shape が separator 剥がれで起動不能なため cargo を直接起用した補助証拠であり、lane25/26 aux の doubled-separator mise shape とは形状が異なる — いずれも canonical でない auxiliary 証拠として区別して記録する。
- artifact generation HEAD: `443b10cdc228f0669b602feaf4add01e78bbb1a7`(round-6 measurement HEAD。現行 clap/vst3 rows 内 `synvelis_sha` は全てこの値と一致する — round-6 で matrix aux を再実行し JSONL を再生成した)。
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

## 測定 oracle(round-2 で実測化)

Pass 12 行は typed rejection の有無だけでなく、rejection 後に production engine を実際に 3 ブロック以上走らせ、次を全行で実測する(`measure_zero_staging` / schedule-late 個別測定)。

- `observed_physical_calls > 0`: process-outcome drain の `Observed` provenance 物理プロセス呼出で非 vacuous を証明。measurement run 前に drain をクリアし、warmup/activation の outcome が混入しない。run が存在しないと測定自体が fail する。
- `partial_application_count`: accepted scheduled group 数 + correlated receipt 数の実測。全 Pass 行で 0 を assert。
- `delivery_count`: correlated delivery receipt の実測。全 Pass 行で 0 を assert。
- `production_output_hash`: 実測 run の CRC(`play-report-crc:<hex>`)。固定文字列は使わない。
- install ledger: additive seam `control_scheduled_install_records` で consumer PlanInstallLedger を実測し record 0 を assert(`install_record_count`/`install_rows_present` は実測値)。
- `receipt_applied_frames`: correlated receipt stream から計算して記録(pre-staging rejection では stream が空であり、空は代入ではなく測定の帰結)。`receipt_requested_frames` は batch 入力の実値。
- `atomic_group_identity`/`correlation`: pre-staging rejection では group が materialize しないため null(その null 自体が pre-staging linearization の正直な証拠)。upstream に到達する `schedule-late` では実測 token `[1,2,3]` と実 frame を記録。
- `schedule-late` は `ScheduledControlRejected` observation channel の非空(3 件)・`ApplyInPast`+`GroupAborted` 構成・apply_at 一致を assert し、receipt channel が upstream contract 上空であることを `receipt_channel.note` で明示する。measurement run 前に process-outcome drain をクリアし warmup/activation の混入を排除した上で observed physical calls を非 vacuity assert し、install ledger を実測する。duplicate/missing/stale/receipt_applied_frames は token-correlated receipt stream(全 status)から計算し、upstream contract 上 receipt stream が空であることの帰結として導出する。
- `queue-full` は 65 個の legacy filler が drain され receipt > 0 であることを非 vacuity 証拠として assert しつつ、correlated artifacts が 0 であることを分離して実測する。

## false flags

全 row で `fake_evidence_promoted=false`、`late_quantization_observed=false` を確認(python で全行走査済み)。`partial_staging_observed`・`duplicate/missing/stale_delivery_observed` は実測 stream からの導出値(全 Pass 行で 0/false)であり代入済み定数ではない。`schedule-late` では callback head への quantize/clamp がないことを receipt の applied_frame 非存在で確認している。unsupported/notrun 行の delivery 系 flag は測定を偽装しないよう null とし、`flags_note` で理由を明示する。

## W=100/B=100 window end

`schedule-window-end-W100-B100` は `offset_frames == window_frames` が half-open window の外として typed rejection になり、clamp/quantize されないことを示す Pass negative row である。

## 残リスク

- NotRun 5 行は injection 経路を design に記録したが実装が間に合わなかった。後続 slice での実装候補。
- Unsupported 5 行のうち `schedule-window-unavailable` は upstream seam の checked_add 到達不能性に依存するため、restart-aware mirror divergence の harness 制御が今後追加されれば Pass 化できる。
