---
id: "SPEC-126tim02liveMidiInputApp01"
type: "spec"
status: "proposed"
title: "TIM-02 live MIDI input app composition — explicit headless subscription slice (synvelis#126)"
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
    - "docs/designs/tim-02-live-midi-input-app.md"
  depends-on:
    - "docs/specs/tim-02-live-midi-input.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/tim-02-midi-transport-production.md"
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/synvelis/issues/126"
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/tim-02-live-midi-input-app.md"
  references: []
  defers: []
  deferred-by: []
---

# TIM-02 live MIDI input app composition — explicit headless subscription slice (synvelis#126)

## What Should Be Built

PR #796 で main に入った generation-scoped live input seam を、production app composition に接続する。headless caller/composition は `ProcessorId`、caller-supplied `Box<dyn MidiInput>`、`InputConfig`、timestamp `ClockAnchor` を明示し、app はその subscription を engine/host generation と同じ寿命で所有する。

input backend の pump は non-RT cadence（この slice では `ui_pump`）だけで行う。RT callback、engine run loop、plugin process から `LiveMidiInputRegistry::pump` を呼ばない。

## Scope

### App composition（`crates/synvelis-app`）

- `compose_routing_engine_with_live_inputs` が explicit subscription map を受け取る。map は `ProcessorId` を key にするため、同一 processor の duplicate subscription を表現できない。
- composition は最初の attach 前に `PluginHostProcessors::register_input(processor, InputConfig)` を投影する。
- composition は `PluginHostProcessors::live_input_registry()` の clone と backend ownership を app-side `LiveMidiInputOwner` へ引き渡す。
- subscription を持つ processor について、composition は freshly attached node control を routing control surface へ渡す前に `set_clock_anchor` を queue する。one-shot control を app が取り込んで control surface を starvation させてはならない。
- `SynvelisApp::ui_pump` は現在の `SessionRoutingEngine::control_generation()` から handle を毎回引き直して non-RT pump する。generation が無い場合は backend を読まない。
- engine attach 差替え、`project.new`、`project.open` では live-input owner を破棄し、旧 generation/backend pair を保持しない。
- `syn.app.capabilities` の `midi.live_input` 節は、注入済み subscription 数、pump cadence、backend 種別、real OS backend が NotRun であることを正直に投影する。

### 非対象

- real OS backend、`ruviform-midi-device` 依存追加、OS port enumeration/open。
- dynamic re-subscription API、recording arm/monitor、track input routing UX。
- GUI、manual Windows workflow、real ABI/virtual endpoint L3。
- SMPTE division、SMF Format 2、MIDI 2.0。
- `crates/synvelis-app/src/engine.rs` や player engine API の追加。

## Acceptance

- AC-APP-LI-01: production composition が explicit subscription を受け取り、attach 前に input registration を投影する。
- AC-APP-LI-02: app-side owner が non-RT `ui_pump` cadence で、現在の control generation に対応する handle を再解決して pump する。
- AC-APP-LI-03: fake instrument を使う production composition fixture で、timed NoteOn/NoteOff が順序どおり plugin `EventList` に届く。
- AC-APP-LI-04: backend drop/unsupported counter が pump stats と cumulative snapshot に残る。
- AC-APP-LI-05: generation 切替後の stale handle は backend queue を消費せず `StaleGeneration` で fail-closed する。
- AC-APP-LI-06: 未 subscription processor は全 generation で input handle を持たない。
- AC-APP-LI-07: engine run を先に実行しても backend queue と plugin delivery が変化せず、RT callback が input subscription に干渉しない。
- AC-APP-LI-08: real OS backend / L3 実走は evidence に NotRun または Deferred と明記される。

## Non-Goals

この slice は input source の選択 UI、monitor/record 意思決定、timestamp calibration の自動計測を提供しない。`ClockAnchor` は headless caller が明示する境界データであり、app composition が推測で捏造しない。
