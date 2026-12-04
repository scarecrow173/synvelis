# TIM-03 observability adoption 設計

## 責務境界

- `ruviform-audio-plugin-bridge`: node ごとの bounded process-outcome channel、upstream outcome provenance、detach token の mint/vend。
- `synvelis-player::RoutingControlDispatch`: generation-scoped control surface の owner。outcome channel の single consumer であり、processor/instance/node/generation/token identity と loss bracket を production evidence へ写す。製品 policy には介入しない。
- `synvelis-player::PluginReportDrain`: 既存の control cadence drain に outcome drain を同報告へ同梱する。UI は新しい policy を持たない。
- `synvelis-app::SessionRoutingEngine`: production engine 経由で control generation/active generation を決め、detach token を read-only identity として vend する。
- `synvelis-app::PluginHostFailureObserver`: host の receipt query/finalize を非 RT observer 経路として expose する。

## process outcome drain

`RoutingControlDispatch::drain_process_outcomes` は output report drain と同じ generation/active-generation gate を使う。foreign generation または inactive generation では channel を drain しない。active な場合だけ各 node で `drain_process_outcomes_with_loss` を呼び、次を返す。

- `ProcessOutcomeObservation`: processor、generation、stable instance id、node、detach token、upstream `ProcessOutcomeReport`
- `ProcessOutcomeLossBracket`: before/after cumulative overflow、loss while draining、前回 production drain からの差分

`ReportDrainReport.process_outcomes` に入れるのは、既存の composition-registered control cadence を production drain owner として使うためである。UI 表示や recovery policyは追加しない。

## detach receipt

control surface は `endpoint_detach_token` を vend するだけで、receipt の解釈は行わない。lifecycle test は production composition で detach 前に `Unobserved(ReturnPending)`、foreign token に `Unknown(ForeignToken)`、generation retire 後に typed `Success` または `Failure(_)`、finalize 後の同 status、reattach token の世代/系列差を確認する。現行 production ownership では retire 後 status は `Failure(DestroyedBeforeReturn)` であり、これは成功へ丸めず lifecycle ordering evidence として記録する。

## capability matrix

`fault-timing`/`full-fault-matrix` は dedicated fault-isolation lane の実測を参照する。`error` は `Observed` provenance の `ProcessStatus::Error`、VST3 `bad_time` は `Observed` provenance の `TAIL_INFINITE` で Pass 判定する。`object-detach-receipt` は stateful boundary lane の receipt evidence を参照する。`note_off/release` は rf#1127 が pin 済みだが、現行 fixture の 24,000 frame note に対し onset 測定窓が 1,280 frame のため release PCM oracle を主張しない Unsupported のまま残す。
