---
id: "DESIGN-126tim02osEndpointMidiInput01"
type: "design"
status: "proposed"
title: "TIM-02 OS-endpoint live MIDI input lane — composition seam and lane design (synvelis#126)"
created: "2026-12-15"
updated: "2026-12-15"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/126"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  implements:
    - "docs/specs/tim-02-os-endpoint-midi-input.md"
  depends-on:
    - "docs/designs/tim-02-live-midi-input-app.md"
---

# TIM-02 OS-endpoint live MIDI input lane — composition seam and lane design

## Composition seam

`compose_routing_engine_with_out_of_process_and_live_inputs` は既存の
`processors_for_routes`（L0/L1 混在 registry 構築）と `finish_composition_with_live_inputs`
（attach 前 `InputConfig` registration・`ClockAnchor` publish・app owner install）を
そのまま合成する薄い production root。ownership/anchor ロジックを複製しない。
in-process form（`compose_routing_engine_with_live_inputs`）と同じ契約:
generation-scoped fail-closed、non-RT pump、未 subscription processor 非配線。

## Lane cadence（重要な設計判断）

synvelis の headless engine は `run()` 呼び出しでのみ frame を進める。したがって:

1. input を先に open（WinMM stamp clock は midiInStart 開始）し、受動 tap で wrap して
   subscription として注入する。
2. composition 完了後、engine を一度も run する前に scripted sequence を output port へ送信する。
   stamp は ms 単位の大きな値になるが、engine frame はまだ 0 であり、全イベントは engine の
   future に写像される（lateness clamp は発生しない）。
3. `ui_pump`（app 所有 non-RT cadence）を deadline 付きで繰り返し、tap の観測列に
   ordered subsequence として到達するまで待つ。
4. `activate_generation_paced` で L1 child activation を待ち、note-off frame + release +
   lookahead をカバーするまで paced run する。

anchor は stamp tick 0 → epoch 0 frame 0。WinMM ms base（`TimeBase::new(1,1000)`）から
48 kHz frame への変換は ×48 で整数 exact。

## Oracle

- onset: `f_on + lookahead`（lookahead = 2 block × 256 frame）未満は strict silence、
  onset は [f_on+lookahead, f_on+lookahead+block) 内。exact landing の場合 attack sample は
  fixture law（triangle −1 × velocity canonical/2^32-1）と bit-exact。
- release: 最後の non-zero sample が stamped note-off + lookahead 以降かつ
  release envelope + 1 block 以内。hanging voice は Fail。
- CC64/pitch bend を含む 4 イベントの ordered subsequence 到達を stamp level で検証
  （PCM に現れない payload の配送証拠）。

## RT 契約

pump は `ui_pump` のみ。engine run loop / RT callback は backend subscription を read しない。
