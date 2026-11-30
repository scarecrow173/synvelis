---
id: "TSPEC-sv122ctltrace0001"
type: "test-spec"
status: "approved"
title: "sv122 CTL-02 SourceMap/ControlTrace 統合 test spec"
created: "2026-05-21"
updated: "2026-05-21"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv122-control-trace-sourcemap.md"
      - type: "file"
        path: "docs/specs/sv122-control-trace-sourcemap.md"
      - type: "file"
        path: "docs/designs/sv122-control-trace-sourcemap.md"
      - type: "file"
        path: "docs/test-specs/sv122-control-trace-sourcemap.md"
      - type: "file"
        path: "evidence/sv122/control-trace-sourcemap-verification.md"
    modified:
      - type: "file"
        path: "crates/synvelis-player/src/routing_control.rs"
      - type: "file"
        path: "crates/synvelis-player/src/trace.rs"
      - type: "file"
        path: "crates/synvelis-player/tests/trace_c3_05.rs"
      - type: "file"
        path: "crates/synvelis-app/src/engine.rs"
      - type: "file"
        path: "crates/synvelis-app/src/ui_ops.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/pc_c4_06_control_op_surface.rs"
      - type: "file"
        path: "crates/synvelis-workspace/src/control.rs"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by: []
  depends-on:
    - "docs/designs/sv122-control-trace-sourcemap.md"
    - "docs/test-specs/pc-c3-e2e-control-trace.md"
    - "docs/test-specs/sf-03-slice6-act06-control-surface.md"
    - "docs/test-specs/sf-04-slice2-controlsession-probe-trace.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies:
    - "docs/specs/sv122-control-trace-sourcemap.md"
  verified-by: []
  references:
    - "crates/synvelis-app/tests/pc_c4_06_control_op_surface.rs"
    - "crates/synvelis-player/tests/ctl_02.rs"
    - "crates/synvelis-player/tests/trace_c3_05.rs"
    - "evidence/sv122/control-trace-sourcemap-verification.md"
  defers: []
  deferred-by: []
---

# sv122 CTL-02 SourceMap/ControlTrace 統合 test spec

## Feature: delivery trace identity

### Rule: delivered plugin target は SourceMap key を持つ

RT-active generation で delivered になった plugin target の delivery projection は、同じ persisted target を持つ `trace_key` を含む。key の project id/revision/graph generation は published SourceMap と一致する。

#### Example

`delivery_status_projection_distinguishes_pending_observed_and_blocked` で delivered row の `trace_key.parameter_target_id`・`project_id`・`project_revision`・`graph_generation` を SourceMap と照合する。

### Rule: routing republish は key を更新する

project commit による routing republish 後、同じ target の新しい delivery evidence は新しい graph generation/project revision を持つ。旧 generation の key を再利用しない。

#### Example

`trace_key_follows_source_map_generation_and_project_revision` で generation 1 と generation 2 の key を比較する。

### Rule: unbound internal target は key を捏造しない

internal strip target は plugin dispatch trace を持たず、delivery `unbound`/`blocked` 分類と `trace_key:null` が共存する。

#### Example

同 test の strip fader row で `unbound` と `null` key を assert する。

## Feature: probe correlation

### Rule: bound target の probe evidence は同じ trace に入る

composite port 経由で記録した `ProbeObservation::Measuring` は、delivery と同じ persisted target identity の `ControlTrace.observed` に入る。probe state wire は target/key/observed slot を投影する。

#### Example

delivery test 内で `record_probe` 後に adapter trace と `syn.probe.state.traces[]` を照合する。

### Rule: unrouted probe evidence は false

verified binding も既存 trace も無い target への `record_probe` は `false` であり、trace を作らない。

#### Example

`ParameterTargetId::new(0xdead)` への record が false であること。

## Feature: non-regression matrix

### Rule: CTL-02 authority を維持する

internal strip/send parameter が plugin ParamId へ配送されないこと、unbound/foreign/stale target が typed evidence に分類されることを既存 `ctl_02` で維持する。

### Rule: trace stage/RT 契約を維持する

`trace_c3_05` の stage independence/expiry/correlation と、`trace_c3_05_rt` の warm RT allocation-free 契約を維持する。

### Rule: transport observation を維持する

`pc_c4_07_transport_observe` の transport generation/clock epoch/loop occurrence projection を維持する。trace integration は observation window を変更しない。

## Deferred / NotRun

real GUI-L2、pixel/input、real plugin ABI EXT-L3、OS/3OS、AudioLens、外部実機 gate は本 slice では NotRun/Deferred。ローカル headless Pass は merge 後 required CI の代替ではない。
