# TIM-02 live MIDI input app composition 証跡

- Base: `ffbf18a0a4b61fbad9ff38e8e193b81e4f72bb0a`（最終検証時に取り込んだ main。slice 着手時 base は `a4b58bedc36b97e9b26cfd0a12f9f3d3bba4c7d1`）
- 検証対象の実装 head: PR head（値は PR 本文に記録）。
- Ruviform resolved rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- 環境: Windows x86_64、Rust 1.99 系 MSVC、mise 管理タスク。
- 前提: PR #796 の player seam（`PluginHostProcessors::register_input`、generation-scoped `LiveMidiInputRegistry`）は main に merge 済み。

## Headless fixture

| Case | 判定 | 観測 |
| --- | --- | --- |
| 明示 subscription の production composition 注入 | Pass | `compose_routing_engine_with_live_inputs` が `BTreeMap<ProcessorId, LiveMidiInput>` を受け、attach 前に `PluginHostProcessors::register_input` へ `InputConfig` を投影。`live_midi_input_subscription_count()=1` |
| ClockAnchor  publish | Pass | `LiveInputProcessorHost` が node 接続時の one-shot `ProcessorConnection.control` 経由で subscription の `ClockAnchor` を publish |
| app-side owner の non-RT pump | Pass | `ui_pump` 1回で owner が現在の `control_generation` に対応する handleを引き直して `registry.pump`。`pump_received=3`/`pump_pushed=3`/`deferred=0`。status `attempted=1`/`succeeded=1`/`wired=true` |
| timed NoteOn/NoteOff 順序配送 | Pass | fake instrument `EventList` が frame 32 `NoteOn(60)` → frame 160 `NoteOff(60)` → frame 160 `NoteOn(62)` を順序どおり記録 |
| backend drop/unsupported counter | Pass | `inject_dropped(2)`/`inject_unsupported(3)` が stats `backend_dropped=2`/`backend_unsupported=3`、snapshot `dropped_backend=2`/`unsupported_backend=3` |
| generation 切替後 stale fail-closed | Pass | generation2 active 後、generation1 handle lookup は `None`、generation2 は subscription を再 mint。app 経由の stale generation1 pump は `StaleGeneration` で backend queue を消費しない |
| 未 subscription processor 非配線 | Pass | 未 subscription chain processor は generation1/generation2 とも handle `None` |
| RT callback 非干渉 | Pass | `engine.run` 単独では backend `pending_len=3` のまま・delivery 0。input は `ui_pump` 後にのみ配送される |
| `midi.live_input` capability 投影 | Pass | subscription 存在時 `state=available`/`pump=non_rt_ui_pump`/`backend=caller_supplied`/`os_backend=not_run`、subscription ゼロでは `unavailable`+理由 |
| real OS backend/device path | Deferred | `ruviform-midi-device` 依存追加と実 device subscription はこの slice 外。Pass 主張なし |
| dynamic re-subscription API | NotRun | この slice の非目標。subscription は composition 時点で固定 |
| recording arm/monitor・track input routing UX・GUI | Deferred | 別 slice/gate。Pass 主張なし |
| real ABI/virtual endpoint L3 | Deferred | 実 ABI・virtual endpoint 実走は後続 L3 gate。Pass 主張なし |

## 正規検証

| コマンド | Exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows `os error 206` で aggregate rustfmt process が起動せず。先行 slice の `tim02-live-midi-input.md`/`tim02-midi-transport-production.md` と同じ環境制約 |
| `mise run check synvelis-app` | 0 | Pass（latest main `ffbf18a0` 取り込み後に再実行） |
| `mise run lint synvelis-app` | 0 | Pass。warnings denied（同上） |
| `mise run test synvelis-app` | 0 | Pass。`tim02_live_midi_input_app` の `production_composition_drives_live_input_and_retires_stale_generation` を含む全 test binary green。artifact-dependent L1 lanes は ignored/NotRun（同上） |
| `mise run test-rt` | 0 | Pass。RT allocation lanes green、FAILED なし。artifact-dependent lanes は filtered/ignored（同上） |

補助証拠（canonical = mise）: `mise exec -- cargo fmt -p synvelis-app -- --check`
は exit 0。これは workspace `fmt-check` の代替とはしない。

## 境界と残件

- この slice は headless subscription の production composition 配線と
  app-side non-RT pump cadence に限定される。OS port enumeration/open、
  real OS backend 注入、動的再 subscription、recording arm/monitor、
  track input routing UX、GUI、manual Windows workflow、real ABI/virtual
  endpoint L3 は別 slice/gate。
- upstream `InputTx::pump` の non-RT 契約を変えない。RT callback や
  engine run loop から registry pump は呼ばない。
- backend の `close` は owner drop/clear 時に呼ばれ、engine/session
  差替えで旧 generation の backend が残らない。
- docs index（`docs/**/README.md`）は生成物として未同期のまま残し、
  Coordinator が統合時に整備する。
- 統合検証は merge 後の main SHA に対する必須 CI 証拠であり、この
  ローカル検証は変更範囲の事前検証である。
