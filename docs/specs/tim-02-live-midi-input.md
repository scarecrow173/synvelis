---
id: "SPEC-126tim02liveMidiInput01"
type: "spec"
status: "proposed"
title: "TIM-02 live MIDI input seam — opt-in generation-scoped headless slice (synvelis#126)"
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
  implemented-by:
    - "docs/designs/tim-02-live-midi-input.md"
  depends-on:
    - "docs/specs/tim-02-midi-node-delivery.md"
    - "docs/specs/tim-02-midi-transport-production.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/tim-02-player-midi-rt-offline.md"
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/synvelis/issues/126"
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/tim-02-live-midi-input.md"
  references: []
  defers: []
  deferred-by: []
---

# TIM-02 live MIDI input seam — opt-in generation-scoped headless slice (synvelis#126)

## What Should Be Built

Ruviform bridge の `InputConfig`/`InputTx` を、`synvelis-player` の
production `PluginHostProcessors` attach 経路に opt-in で接続する。
この slice は headless mock backend に限定し、live MIDI input の
generation lifetime、fail-closed stale handle、timed NoteOn/NoteOff
配送、順序、backend drop/unsupported counter を固定する。

real OS backend、実 ABI/virtual endpoint、project/track input routing
UX、recording arm/monitor、manual Windows workflow、GUI はこの slice
の対象外である。それらは Pass とせず、後続 slice/gate に Deferred
または NotRun として残す。

## Scope

### Player seam（`crates/synvelis-player`）

- `PluginHostProcessors::register_input(processor, InputConfig)` で
  semantic processor 単位に live input を opt-in する。未登録
  processor は従来どおり `AttachConfig::input = None` であり、
  input leg を持たない。
- `unregister_input` は今後の connect にだけ効く。既に attach 済みの
  generation は lease 退役まで input を保持する。登録変更は
  `registration_epoch` に反映され、prepare/publish drift detection
  から隠れない。
- attach 成功時の `Attached::input_tx` は `LiveMidiInputRegistry` の
  `(generation, processor)` slot に保持する。composition root は
  publish 済み generation から `LiveMidiInputHandle` を引き、
  non-RT cadence で `registry.pump(handle, input)` を駆動する。
- stale/unknown handle は backend を読まず
  `LiveMidiInputError::StaleGeneration` を返す。generation 切替や
  detach 後に旧 channel へ誤配送しない fail-closed 契約である。
- registry snapshot は upstream `InputTx` の cumulative
  `dropped_backend`/`unsupported_backend`/`deferred` をそのまま
  観測用に公開する。

### 非対象

- `ruviform-midi-device` 等の依存追加、real OS backend 接続。
- recording arm/monitor、track input routing UX、manual workflow。
- GUI、実 ABI/virtual endpoint 実走、SMPTE/Format2/MIDI2 の acceptance。

## Acceptance

- AC-LI-01: opt-in processor の production attach が `InputTx` を
  registry に接続し、未 opt-in processor は input slot を持たない。
- AC-LI-02: mock backend の timed NoteOn/NoteOff が production
  routing attach 経路で plugin `EventList` に順序どおり届く。
- AC-LI-03: backend drop/unsupported counter が pump stats と
  cumulative snapshot に失われず残る。
- AC-LI-04: generation 切替後の stale handle は backend queue を
  消費せず `StaleGeneration` で fail-closed する。
- AC-LI-05: 登録変更が capability/registration drift detection に
  参加する。
- AC-LI-06: real OS backend / L3 実走は evidence に NotRun または
  Deferred と明記される。

## Non-Goals

live input seam は transport の所有権を変えない。clip plan staging、
transport chase、process boundary provenance は既存 TIM-02/TIM-03
契約のままである。input pump は non-RT orchestration であり、RT
callback からは呼ばない。
