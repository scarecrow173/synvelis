---
id: "DESIGN-126tim02liveMidiInputApp01"
type: "design"
status: "draft"
title: "TIM-02 live MIDI input app composition — owner/pump/anchor ownership"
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
  implements:
    - "docs/specs/tim-02-live-midi-input-app.md"
  implemented-by: []
  depends-on:
    - "docs/designs/tim-02-live-midi-input.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/designs/tim-02-midi-transport-production.md"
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

# TIM-02 live MIDI input app composition — owner/pump/anchor ownership

## Context

PR #796 の `LiveMidiInputRegistry` は `(generation, processor)` scoped handle と fail-closed pump を提供するが、app composition は registry clone・backend owner・pump cadence・clock anchor publication を持っていなかった。`RoutingControlDispatch` は `ProcessorControl` の one-shot control を vend して消費するため、app が独立に `take_processor_control` すると control surface を starvation させる。したがって app 側に control handle を複製する設計は取れない。

## Decision

### D1 — subscription は composition 入力として表現する

`LiveMidiInputSubscriptions = BTreeMap<ProcessorId, LiveMidiInput>` を composition API の入力にする。key 型により duplicate processor subscription は表現不能である。`LiveMidiInput` は backend、`InputConfig`、timestamp `ClockAnchor` を一つの境界データとして束ねる。app は OS port を列挙せず、backend を自ら開かない。

### D2 — registration は host が engine へ渡る前に投影する

`finish_composition_with_live_inputs` は `PluginHostProcessors` を box する前に `register_input(processor, config)` を呼ぶ。これにより registration epoch/capability drift は PR #796 の player seam に統一され、app 側に重複した registration state を作らない。

### D3 — anchor publish は composition-local host adapter の責務

`LiveInputProcessorHost` は `PluginHostProcessors` に委譲する薄い `ProcessorHost` adapter である。`connect`/`connect_with_offline_attestation` が返した `ProcessorConnection` 内の control を、routing control surface へ渡す前に一時的に使い、subscription anchor を `set_clock_anchor` へ queue する。control 自体は connection に残したまま返すため、one-shot ownership は変わらない。queue 済み message は node の callback head で適用される。

この adapter は app composition の責務（caller supplied anchor と production attach の接続）だけを持ち、`synvelis-player` や `SessionRoutingEngine` に新 API を追加しない。

### D4 — backend ownershipと pump は `LiveMidiInputOwner` に集約する

`LiveMidiInputOwner` は registry clone と `ProcessorId -> Box<dyn MidiInput>` を保持する。`SynvelisApp::pump_live_midi_inputs` は現在の routing engine から `control_generation()` を読み、owner はその generation で handle を毎回再解決する。handle を owner に cache しない。generation absent/unwired/stale/input error を混同せず、per-processor status には最後の typed pump result と cumulative snapshot を残す。

### D5 — pump は `ui_pump` だけに接続する

`ui_pump` は既存 control cadence の一部として `pump_live_midi_inputs` を呼ぶ。engine `run` や RT callback からは呼ばない。`ui_pump` が control generation を持たない間は backend queue を消費しない。これは fail-closed であり、イベントを勝手に frame 0 へ割り当てない。

### D6 — owner lifetime は engine/session pair に従う

`attach_routing_engine` は新しい engine pair をインストールする前に owner を clear し、composition は attach 後に新しい ownerを install する。`project.new`/`project.open` でも clear する。owner drop時は各 backendの `close` を呼び、旧 project/session の backendが新しい generationへ誤配送されることと subscription resourceの滞留を防ぐ。

## Failure semantics

- subscription 対象 processorが project に存在しない、または未 connect の generationでは、owner status は `wired=false`/unwired となり、backend を読まない。
- control が無い connection に anchor を publish しようとした場合は `ProcessorConnectError::Invalid` で connect を失敗させる。queue overflow は `Lifecycle` に写す。どちらも通常の connection drop/teardownに従う。
- stale handle pump は player registry の `StaleGeneration` をそのまま返し、backend `read` を呼ばない。
- backend `read` 失敗は `LiveMidiInputError::Input` として残し、stale generationと区別する。

## Boundaries not crossed

real OS backend、dynamic re-subscription、recording/monitor UX、GUI、real ABI/virtual endpoint L3、engine.rs API 追加は行わない。`ClockAnchor` の自動校正も行わず、headless caller の明示入力に限定する。
