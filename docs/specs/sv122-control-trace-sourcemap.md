---
id: "SPEC-sv122ctltrace0001"
type: "spec"
status: "approved"
title: "sv122 CTL-02 SourceMap/ControlTrace 統合仕様"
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
  implemented-by:
    - "docs/designs/sv122-control-trace-sourcemap.md"
  depends-on:
    - "docs/discovery/sv122-control-trace-sourcemap.md"
    - "docs/specs/sf-03-map-semantic-runtime-contract.md"
    - "docs/specs/pc-c3-control-trace-projection.md"
    - "docs/specs/sf-04-slice2-controlsession-probe-trace.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/sv122-control-trace-sourcemap.md"
  references:
    - "evidence/sv122/control-trace-sourcemap-verification.md"
  defers: []
  deferred-by: []
---

# sv122 CTL-02 SourceMap/ControlTrace 統合仕様

## Feature: target identity correlation

### Rule: delivery status は trace key を evidence として持つ

`ControlDeliveryStatus` は persisted `ParameterTargetId` に対応する `ControlTraceKey` を optional evidence として持つ。trace evidence が無い target では `null` を保持し、成功・失敗の表示から key を推測してはならない。

### Rule: key identity は SourceMap に pin される

trace key の `project_id`・`project_revision`・`graph_generation` は、attach/sync した routing generation に一致する published `RoutingSourceMap` 由来でなければならない。caller が指定した revision や surface generation をそのまま key に転写してはならない。

### Rule: generation republish で旧 key を再利用しない

routing generation が再 publish されたら、surface の trace context は新しい SourceMap の revision/graph generation に従う。旧 generation の key を新しい delivery evidence に表示してはならない。

## Feature: single-owner dispatch trace

### Rule: node report drain owner は一つだけ

production control path で使う `ParamDispatch` は `DispatchTraceAdapter` が所有し、report drain は adapter の `observe_cycle` だけが行う。`RoutingControlDispatch`・probe projection・workspace は別 owner を作らない。

### Rule: 全 plan install path は correlation window に入る

ordinary parameter dispatch、transport-generation 明示 dispatch、session dispatch、MIDI install/clear、musical refresh、boundary session 経由 install の成功時は、adapter の bounded revision→generation correlation window を更新する。失敗時は何も記録しない。

### Rule: plugin binding authority を弱めない

`PluginBindingSession` の atomic pin validation と CTL-02 の unbound/stale/blocked 分類を変更しない。internal strip/send target を plugin parameter へ配送してはならない。raw/phantom parameter id を target identity へ逆写像してはならない。

## Feature: probe evidence correlation

### Rule: probe lifecycle と trace owner は分離したまま合成する

`ProbeTraceBridge` は subscription/capture/drain の owner、`RoutingControlDispatch` は control trace owner。composition root の `ProbeTracePort` は lifecycle を bridge、record/trace を control surface へ振り分ける。

### Rule: unrouted probe evidence は visible drop

`record_probe` は target の verified binding か既存 trace を持つ adapter にだけ記録する。route が無ければ `false` を返し、観測値を捏造しない。

## Feature: wire projection

### Rule: missing は missing のまま出す

delivery projection の `trace_key`、probe state の trace key/slot は存在する evidence だけを写す。unbound internal target・no engine・no surface・未配送 target で key を作らない。

### Rule: typed failure を成功へ潰さない

pending/blocked/stale/unbound/unknown の既存分類を維持する。trace key が存在しても delivery state を `observed` に引き上げる根拠にしない。
