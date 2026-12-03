---
id: "TSPEC-126tim02liveMidiInput01"
type: "test-spec"
status: "proposed"
title: "TIM-02 live MIDI input seam — headless fixture matrix"
created: "2026-12-01"
updated: "2026-12-01"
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
    - "docs/specs/tim-02-live-midi-input.md"
    - "docs/designs/tim-02-live-midi-input.md"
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
    - "docs/specs/tim-02-live-midi-input.md"
    - "docs/designs/tim-02-live-midi-input.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-02 live MIDI input seam — headless fixture matrix

## Purpose

`crates/synvelis-player/tests/tim02_live_midi_input.rs` が、
`ruviform_audio_core::midi_input::mock` と production
`PluginHostProcessors`/`RoutingEngine` attach 経路だけを使い、live
MIDI input seam の opt-in、delivery、counter、generation retirement
を headless に検証する fixture matrix である。

この matrix は real OS backend、実 ABI/virtual endpoint、GUI、
recording arm/monitor、manual workflow の Pass を意味しない。

## Feature

opt-in processor だけが `AttachConfig.input=Some(InputConfig)` で
attach され、その `InputTx` が generation lease と同じ寿命の
registry slot に入る。non-RT pump は timed input を upstream
`InputStage` へ供給し、RT callback head で plugin node event list
へ写像される。

## Rules

- Rule: input registration は semantic processor 単位。未登録
  processor には input slot を作らない。
- Rule: registration 変更は `registration_epoch` に反映され、
  prepare/publish drift detection から隠れない。
- Rule: pump は generation/processor/node の一致した live slot にだけ
  許可される。stale/unknown handle は backend を read せず
  `StaleGeneration` を返す。
- Rule: timed event の順序は backend queue 順を保ち、same-tick 順も
  入れ替えない。
- Rule: backend drop/unsupported counter は pump stats と cumulative
  snapshot の両方で観測できる。
- Rule: input pump は non-RT。RT callback では呼ばない。

## Cases

| Case | AC | Fixture / oracle | 状態 |
| --- | --- | --- | --- |
| LI-01 opt-in/未 opt-in | AC-LI-01 | direct production `connect` で opt-in processor のみ handle が出る。未 opt-in は `None` | Pass |
| LI-02 detach retirement | AC-LI-04 | lease drop 後の handle lookup は `None`、pump は `StaleGeneration` | Pass |
| LI-03 registration drift | AC-LI-05 | unregister が capability generation を進める | Pass |
| LI-04 production delivery/order | AC-LI-02 | `RoutingEngine` publish 後、frame 32 NoteOn(60) → frame 160 NoteOff(60) → frame 160 NoteOn(62) を fake instrument `EventList` が順序どおり記録 | Pass |
| LI-05 counters | AC-LI-03 | `inject_dropped(2)`/`inject_unsupported(3)` が stats `backend_dropped=2`/`backend_unsupported=3` と snapshot `dropped_backend=2`/`unsupported_backend=3` に残る | Pass |
| LI-06 stale generation fail-closed | AC-LI-04 | generation2 active 後、generation1 handle で pump が `StaleGeneration`。`pending_len` 不変で backend queue を消費しない | Pass |
| LI-07 RT input counter | AC-LI-02 | `control.snapshot().input` が mapped/delivered 3、rejected 0 | Pass |
| LI-08 real OS backend | 後続 gate | `ruviform-midi-device` 依存・実 device subscription | NotRun/Deferred |
| LI-09 real ABI/virtual endpoint | 後続 gate | L3 external acceptance | NotRun/Deferred |
| LI-10 recording arm/routing UX/GUI | 後続 slice | app/workspace lease 外 | NotRun/Deferred |

## Verification boundary

実行コマンドは `mise run test synvelis-player --test tim02_live_midi_input`
を直接の fixture oracle とし、canonical lane として
`mise run check/lint/test synvelis-player` および `mise run test-rt`
で非回帰を確認する。結果と未実施 gate は
`evidence/sv126/tim02-live-midi-input.md` に記録する。
