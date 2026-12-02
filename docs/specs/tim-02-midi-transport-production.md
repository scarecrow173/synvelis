---
id: "SPEC-126tim02midiTransportProd01"
type: "spec"
status: "proposed"
title: "TIM-02 MIDI transport production matrix — app-owned transport と staging ownership (synvelis#126)"
created: "2026-12-03"
updated: "2026-12-03"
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
  implemented-by:
    - "docs/designs/tim-02-midi-transport-production.md"
  depends-on:
    - "docs/specs/tim-02-midi-node-delivery.md"
    - "docs/specs/tim-02-player-midi-rt-offline.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/tim-02-app-ops-smf.md"
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/synvelis/issues/126"
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/tim-02-midi-transport-production.md"
  references: []
  defers: []
  deferred-by: []
---

# TIM-02 MIDI transport production matrix — app-owned transport と staging ownership

## What Should Be Built

Issue #126 の partial slice として、production control surface
（`SessionRoutingEngine::control_apply_transport` →
`RoutingControlDispatch::boundary_stage_window`）から適用する
Play/Pause/Stop/Seek/SetLoop/ClearLoop に対し、staging 済み
MIDI clip の event ordering、note release、note chase、hanging
voice 0 を headless fake instrument の `EventList` oracle で検証する。

その前提として、MIDI clip staging と transport ownership の境界を
修正する。`RoutingControlDispatch::stage_midi_plan` は content
install のみを行い、`TransportCommand::Play` を暗黙に push しない。
transport state を進める責務は app-owned transport seam または
node を所有する driver に残る。

## Scope

- `crates/synvelis-player/src/routing_control.rs`:
  `stage_midi_plan` から暗黙 `Play(due=0)` push とその
  `staged_transport` mirror 記録を除去し、契約文書を修正する。
- `crates/synvelis-player/src/dispatch.rs`: `dispatch_midi` が
  transport anchor を要求しない既存契約の参照先を explicit
  transport seam に修正する。
- `crates/synvelis-app/tests/tim02_midi_transport.rs`: fake
  instrument の position-domain `EventList` を oracle に、
  ownership、ordering、pause/stop/seek/loop/clear、hanging voice
  evidence を固定する。
- `crates/synvelis-app/tests/tim02_midi_delivery.rs` と
  `crates/synvelis-player/tests/tim02_midi_node_delivery.rs`:
  新しい ownership 契約へ追従し、boundary 経路では explicit
  Play を staging して配送を検証する。

## Acceptance Criteria

1. MIDI clip staging だけでは fake instrument に event が配送され
   ず、app-owned `control_apply_transport(Play)` 後に同じ staged
   content が配送される。
2. routing generation swap で同じ MIDI content が再 staging されて
   も、fresh node control に暗黙 `Play` が作られない。
3. 同時刻 NoteOff→NoteOn、region-start controller chase→NoteOn
   の順序が position-domain `EventList` で観測できる。
4. Seek into sustained note で release→retrigger、Pause で
   frozen-position release と resume chase、Stop で position 0
   release と後続 Seek+Play の再構成が観測できる。
5. Loop boundary で sustained note の release→retrigger、内側
   note/controller event の lap ごとの refire、ClearLoop 後の
   natural off と terminal AllNotesOff が観測できる。
6. 観測した note について NoteOn と NoteOff が対応し、hanging
   voice が 0 である。terminal CC123 が配送される。
7. 既存 `tim02_midi_playback`、`tim02_midi_node_delivery`、
   `tim02_midi_delivery` が回帰しない。

## Honest Limits

- Ruviform `transport_bridge.rs` は non-note payload の state chase
  を deliberately deferred と明記する。このため Seek/loop
  discontinuity における dynamic controller-state chase は本 slice
  では **Unsupported** とし、Pass と記録しない。region-start
  controller chase と loop 内 controller event replay は検証する。
- app production surface に独立した Panic command は存在せず、
  upstream の panic 意味論は Stop + release/re-anchor で表現される。
  本 slice は Stop release を観測し、独立 Panic command は
  **Unsupported** として扱う。driver-level panic/resume は既存
  `tim02_midi_playback` で検証済みである。
- offline render、real OS MIDI backend、GUI、MIDI 2.0、物理機材は
  対象外（NotRun/Deferred）。本 spec は headless evidence のみを
  主張する。

## Out of Scope

- upstream Ruviform の変更、controller-state chase の基盤実装。
- 広い transport redesign、app transport state の永続化や
  generation swap への状態引継ぎ。
- real OS/GUI/L3 acceptance、offline render、MIDI2。
- docs index（`docs/**/README.md`）の編集・再生成。
