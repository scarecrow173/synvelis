---
id: "DESIGN-126tim02liveMidiInput01"
type: "design"
status: "draft"
title: "TIM-02 live MIDI input seam — registry ownership と generation fail-closed"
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
  implements:
    - "docs/specs/tim-02-live-midi-input.md"
  implemented-by: []
  depends-on:
    - "docs/designs/tim-02-midi-node-delivery.md"
    - "docs/specs/tim-02-midi-transport-production.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# TIM-02 live MIDI input seam — registry ownership と generation fail-closed

## Context

現行 `PluginHostProcessors::connect` は upstream `AttachConfig.input`
を `None` 固定にしていた。Ruviform 側では `InputConfig` を渡すと
`Attached.input_tx` が返り、non-RT pump で timed MIDI input を
plugin node の `InputStage` へ供給できる。Synvelis が追加すべき
責務は、upstream channel を直接外部へ露出せず、routing generation
と同じ寿命で pump を制御することである。

## Decision

### D1 — opt-in registration は host capability の一部

`PluginHostProcessors` が `BTreeMap<ProcessorId, InputConfig>` を
持つ。`register_input`/`unregister_input` は `registration_epoch`
を進めるため、prepare 後・publish 前の drift は既存の
`PluginCapabilityChanged` fail-closed で検出される。unregister は
future connect にだけ効き、既存 generation の lease を遡って変更
しない。

### D2 — registry は `(generation, processor)` を key にする

`LiveMidiInputRegistry` は generation scoped slot に `InputTx` と
attach 済み `NodeId` を保持する。公開 handle は `(generation,
processor, node)` の Copy 証跡で、`InputTx` 本体ではない。すべての
`pump`/`snapshot` は registry slot を再検査するため、呼び出し側が
旧 generation の channel を直接握り続けることはできない。

### D3 — input slot は `ProcessorLease` の teardown に捕捉される

attach 成功時に mint した `LiveMidiInputLease` は、既存 plugin
lease closure の中で最初に drop される。generation が RT active で
なくなり retained connection を engine が破棄すると、input slot は
plugin teardown と同じ境界で退役する。stale handle は backend を
読まず `StaleGeneration` を返すので、誤配送も backend queue の
暗黙消費もない。

### D4 — pump は non-RT orchestration

`InputTx::pump` は upstream 契約どおり non-RT であり、backend
queue の lock と bounded staging bufferを使う。Synvelis composition
root は audio callback ではなく UI/control/input cadence で pump
する。この slice は composition root app 配線を持たず、player の
seam と headless oracle に限定する。

### D5 — clock anchor は既存 control plane を使う

`PluginNodeControl::set_clock_anchor` は input leg 有無を upstream
で検査する。Synvelis は anchor ownership を複製せず、generation の
`ProcessorControl` から投資する。headless fixture は frame base と
identity anchorを使い、timestamp chase fidelity の外側にある input
seam だけを検証する。

## Failure semantics

- opt-in 済みなのに upstream attach が `input_tx=None` を返した場合は
  `ProcessorConnectError::Invalid` で fail-closed し、instance は
  通常 teardown に入る。
- 同一 `(generation, processor)` の duplicate input connect は
  authoritative pump を一意にできないため `Invalid`。
- backend `read` 失敗は `LiveMidiInputError::Input(DeviceError)` と
  して返し、stale と混同しない。
- `InputTx` の deferred/drop/unsupported counter は合計せず、別々の
  観測値として残す。

## Boundaries not crossed

real OS backend、recording arm/monitor、track routing UX、GUI、実
ABI/virtual endpoint は変更しない。Ruviform 側変更も行わない。
