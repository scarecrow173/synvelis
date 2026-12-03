# TIM-02 live MIDI input seam 証跡

- Base: `0b57739bc3769e5b2bdc089a9edbf0a4834e20e8`（slice 着手時 main。最終統合対象 main は PR 本文に記録）
- 検証対象の実装 head: 未コミット/PR head は PR 本文に記録する。
- Ruviform resolved rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- 環境: Windows x86_64、Rust 1.99 系 MSVC、mise 管理タスク。

## Headless fixture

| Case | 判定 | 観測 |
| --- | --- | --- |
| LI-01 opt-in/未 opt-in | Pass | opt-in processor は `LiveMidiInputHandle` を返し、未 opt-in processor は `None`。production `PluginHostProcessors::connect` 経路 |
| LI-02 detach retirement | Pass | connection lease drop で handle lookup が `None`、旧 handle の pump は `StaleGeneration` |
| LI-03 registration drift | Pass | `unregister_input` が `capability_generation` を進める |
| LI-04 production delivery/order | Pass | production routing attach/publish 経路で frame 32 `NoteOn(60)` → frame 160 `NoteOff(60)` → frame 160 `NoteOn(62)` を fake instrument `EventList` が順序どおり記録 |
| LI-05 backend counters | Pass | `inject_dropped(2)`/`inject_unsupported(3)` が stats `backend_dropped=2`/`backend_unsupported=3`、snapshot `dropped_backend=2`/`unsupported_backend=3` |
| LI-06 stale generation fail-closed | Pass | generation2 active 後の generation1 handle pump は `StaleGeneration`。`pending_len` 不変で backend queue を消費しない |
| LI-07 RT-side input counters | Pass | `control.snapshot().input` は mapped/delivered 3、rejected 0 |
| real OS backend/device path | Deferred | `ruviform-midi-device` 依存追加と実 device subscription はこの slice 外。Pass 主張なし |
| real ABI/virtual endpoint L3 | Deferred | 実 ABI・virtual endpoint 実走は後続 L3 gate。Pass 主張なし |
| recording arm/monitor/routing UX/GUI | Deferred | app/workspace/UI lease 外。Pass 主張なし |

## 正規検証

| コマンド | Exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows `os error 206` で aggregate rustfmt process が起動せず。既存 `tim02-midi-transport-production.md` と同じ環境制約 |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass。warnings denied |
| `mise run test synvelis-player` | 0 | Pass。`tim02_live_midi_input` 2 passed を含む全 player test green、artifact-dependent L1/real ABI ignored は NotRun |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass。warnings denied |
| `mise run test synvelis-app` | 0 | Pass |
| `mise run test-rt` | 0 | Pass。RT allocation lanes green。artifact-dependent lanes は ignored/NotRun |

補助証拠（canonical = mise）: `mise exec -- cargo fmt -p synvelis-player -- --check`
は exit 0。これは workspace `fmt-check` の代替とはしない。

## 境界と残件

- この slice は `synvelis-player` の seam と headless mock oracle に限定
  される。app composition root への input subscription 配線、track input
  routing UX、recording arm/monitor、manual Windows workflow は別 slice。
- upstream `InputTx::pump` の non-RT 契約を変えない。RT callback から
  registry pump を呼ぶ設計ではない。
- docs index（`docs/**/README.md`）は生成物として未同期のまま残し、
  Coordinator が統合時に整備する。
- 統合検証は merge 後の main SHA に対する必須 CI 証拠であり、この
  ローカル検証は変更範囲の事前検証である。
