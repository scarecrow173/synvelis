---
id: "TSPEC-126tim02liveMidiInputApp01"
type: "test-spec"
status: "proposed"
title: "TIM-02 live MIDI input app composition — headless production fixture matrix"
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
    - "docs/specs/tim-02-live-midi-input-app.md"
    - "docs/designs/tim-02-live-midi-input-app.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/tim-02-live-midi-input.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies:
    - "docs/specs/tim-02-live-midi-input-app.md"
    - "docs/designs/tim-02-live-midi-input-app.md"
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-02 live MIDI input app composition — headless production fixture matrix

## Purpose

`crates/synvelis-app/tests/tim02_live_midi_input_app.rs` が、production composition root `compose_routing_engine_with_live_inputs`、fake instrument、upstream mock MIDI backendだけを使い、explicit subscription、non-RT pump、delivery/order、counter、generation fail-closed、RT 非干渉を検証する fixture matrix である。

この matrix は real OS backend、OS port enumeration/open、実 ABI/virtual endpoint、GUI、recording arm/monitor、manual workflow の Pass を意味しない。

## Feature

headless caller は `ProcessorId` と caller-supplied `Box<dyn MidiInput>` を composition へ明示注入する。composition は attach前 registration、generation-scoped registry clone、anchor publication、app owner installを行い、app の `ui_pump` が現在の control generationから handle を再解決して non-RT pump する。

## Rules

- Rule: subscription は semantic processor 単位で明示する。未 subscription processorには input slotを作らない。
- Rule: `InputConfig` registration は最初の attach 前に完了する。
- Rule: pump は non-RT `ui_pump` でだけ行う。RT callback/engine run loopで backendを read しない。
- Rule: owner は handle を cacheせず、現在の control generation から毎回引き直す。
- Rule: timed event の backend queue 順と same-tick 順を保持する。
- Rule: backend drop/unsupported counter は pump stats と cumulative snapshotで観測できる。
- Rule: stale generation handle は backend queue を消費せず `StaleGeneration` で fail-closed する。

## Cases

| Case | AC | Fixture / oracle | 状態 |
| --- | --- | --- | --- |
| APP-LI-01 explicit composition wiring | AC-APP-LI-01/02 | production composition 後、subscription count=1、control generation に subscribed processor の handle がある | Pass |
| APP-LI-02 unsubscribed processor | AC-APP-LI-06 | 同 strip の未 subscription processorは generation1/2 の両方で `handle=None` | Pass |
| APP-LI-03 RT non-interference | AC-APP-LI-07 | `engine.run(1)` 単独では mock backend `pending_len=3` のまま、fake instrument delivery は空 | Pass |
| APP-LI-04 non-RT pump stats/counter | AC-APP-LI-02/04 | `ui_pump` 後、stats received/pushed 3、deferred 0、backend dropped 2、unsupported 3。owner status attempted/succeeded 1 | Pass |
| APP-LI-05 timed delivery/order | AC-APP-LI-03 | pump後の `engine.run(2)` で NoteOn(60) → NoteOff(60) → NoteOn(62) が frame offset 32 → 160 → 160 の順で plugin `EventList` に届く | Pass |
| APP-LI-06 cumulative snapshot | AC-APP-LI-04 | owner snapshot dropped_backend=2、unsupported_backend=3、deferred=0 | Pass |
| APP-LI-07 stale generation fail-closed | AC-APP-LI-05 | generation2 active後、generation1 handle pump は `StaleGeneration`。`pending_len` 不変 | Pass |
| APP-LI-08 generation re-mint | AC-APP-LI-01/05 | generation2 で subscribed processorの live handleが再発行され、generation1 handleは消える | Pass |
| APP-LI-09 capability projection | AC-APP-LI-08 | `midi.live_input` が subscription count/pump/backend/OS gate を正直に報告する | Pass |
| APP-LI-10 real OS backend | 後続 gate | `ruviform-midi-device` 依存・実 device subscription | NotRun/Deferred |
| APP-LI-11 real ABI/virtual endpoint | 後続 gate | L3 external acceptance | NotRun/Deferred |
| APP-LI-12 recording/routing UX/GUI | 後続 slice | app/workspace/UI lease外 | NotRun/Deferred |

## Verification boundary

直接の fixture oracle は `mise run test synvelis-app --test tim02_live_midi_input_app`。canonical lane として `mise run check synvelis-app`、`mise run lint synvelis-app`、`mise run test synvelis-app`、`mise run test-rt` で非回帰を確認する。結果と未実施 gate は `evidence/sv126/tim02-live-midi-input-app.md` に記録する。
