---
id: "TSPEC-126tim02midiTransportProd01"
type: "test-spec"
status: "proposed"
title: "TIM-02 MIDI transport production matrix — headless fixture matrix"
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
  implemented-by: []
  depends-on:
    - "docs/specs/tim-02-midi-transport-production.md"
    - "docs/designs/tim-02-midi-transport-production.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/tim-02-midi-node-delivery.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies:
    - "docs/specs/tim-02-midi-transport-production.md"
    - "docs/designs/tim-02-midi-transport-production.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-02 MIDI transport production matrix — headless fixture matrix

## Purpose

production composition（project rebuild → `SessionRoutingEngine`
→ `RoutingControlDispatch` → boundary-declared fake instrument）
で、MIDI clip staging と app-owned transport の責務境界、および
Play/Pause/Stop/Seek/SetLoop/ClearLoop 下の ordering/release/
note chase/hanging voice を検証する。fixture は
`crates/synvelis-app/tests/tim02_midi_transport.rs`。全て fake
instrument の position-domain `EventList` を oracle とし、実 OS
MIDI・GUI・offline render の Pass を意味しない。

## Feature

staged MIDI clip は content として install され、transport は
`control_apply_transport` による explicit command のみで進む。
不連続では発音中 voice が release され、対象位置で仍在 note が
retrigger され、loop/clear 後も hanging voice が残らない。

## Rules

- Rule: `stage_midi_plan` は content install のみであり、
  `Play` を push しない。staging 直後の `EventList` は空。
- Rule: generation swap 後の再 staging も `Play` を fabricate
  しない。
- Rule: app-owned `control_apply_transport(Play)` は boundary
  session 経由で staged content の配送を開始する。
- Rule: 同時刻 ordering は NoteOff → controller state → NoteOn。
- Rule: Seek/Pause/Stop/loop wrap は発音中 note を release し、
  仍在 note を destination/loop-start position で retrigger する。
- Rule: dynamic controller-state chase（seek/loop discontinuity
  後の latest controller state 再送）は upstream deferred のため
  Unsupported と記録し、Pass にしない。region-start chase と
  loop 内 controller event の replayは観測する。
- Rule: note ごとに NoteOn/NoteOff が対応し、terminal CC123
  （All Notes Off）が配送される。
- Rule: 独立 Panic command は production surface に存在しない
  ため Unsupported。Stop release と driver-level panic/resume
  回帰を区別する。

## Examples

`tim02_midi_transport.rs`:

- `staging_does_not_start_transport_until_app_applies_play`:
  staging 直後は無音、explicit Play 後に key 60 が配送。
- `generation_swap_does_not_fabricate_play`: routing chain edit
  による generation swap 後、fresh surface の observed transport
  status が `Stopped`。
- `same_tick_off_chase_on_order_and_no_hanging_voices`:
  frame 0 で CC chase → NoteOn、frame 2400 で NoteOff → NoteOn×2、
  terminal CC123、key 60/62/64 の on/off 数一致。
- `seek_into_sustained_note_releases_chases_and_retriggers`:
  frame 10000 で NoteOff → NoteOn、natural off frame 19000。
- `pause_releases_and_resume_chases_at_frozen_position`:
  frame 2560 で pause release、pause 中の追加 event 0、resume
  で同位置 retrigger。
- `stop_releases_then_seek_play_reconstructs_target_state`:
  Stop が position 0 の release だけを出し、後続 Seek+Play が
  frame 10000 で note を再構成。
- `loop_wrap_release_chase_refire_and_clear_finish_cleanly`:
  loop start frame 5000 で release→retrigger、interior note と
  controller event が複数 lap で refire、ClearLoop 後 natural
  off frame 20000・terminal CC123 frame 25000、on/off 数一致。

追従回帰:

- `tim02_midi_delivery.rs` の delivery fixture は boundary を
  declaration し、explicit `control_apply_transport(Play)` 後に
  compiled frame どおりの配送を検証する。
- `tim02_midi_node_delivery.rs` は undeclared direct staging が
  playback を開始しないことを固定し、boundary fixtureのみ
  `boundary_stage_window(Play)` で delivery を検証する。
- `tim02_midi_playback.rs` は driver-owned transport、panic +
  resume、RT/offline parity の既存 oracle として実行する。

## Guarantees

- fixture は division 960 = project PPQN、48 kHz、256 frames/
  block、tempo 120 BPM 相当（1 tick = 25 frames）で決定的。
- position-domain frame は physical node cursor と混同しない。
- 未実行・未サポートを Pass と記録しない。

## Non-goals

- dynamic controller-state chase の upstream 実装。
- 独立 Panic command、generation swap への transport state 引継ぎ。
- real OS MIDI backend、GUI、offline render、MIDI 2.0、物理機材。
