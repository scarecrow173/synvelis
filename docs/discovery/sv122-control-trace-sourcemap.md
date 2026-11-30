---
id: "DISC-sv122ctltrace0001"
type: "discovery"
status: "approved"
title: "sv122 CTL-02 SourceMap/ControlTrace 統合 discovery"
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
    - "docs/specs/sf-03-map-semantic-runtime-contract.md"
    - "docs/specs/pc-c3-control-trace-projection.md"
    - "docs/specs/sf-04-slice2-controlsession-probe-trace.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "evidence/sv122/control-trace-sourcemap-verification.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "crates/synvelis-player/src/routing_control.rs"
    - "crates/synvelis-player/src/trace.rs"
    - "crates/synvelis-app/src/engine.rs"
    - "crates/synvelis-app/tests/pc_c4_06_control_op_surface.rs"
  defers: []
  deferred-by: []
---

# sv122 CTL-02 SourceMap/ControlTrace 統合 discovery

## 目的

CTL-02 の delivery-status surface を SF-03 `RoutingSourceMap` / PC-C3 `ControlTrace` と同じ persisted `ParameterTargetId` identity で結び付ける。対象は headless OS-L1 の結線と回帰 matrix であり、real GUI、pixel/input、外部実機、AudioLens 連携は完了条件にしない。

## 確認した分断

- production の制御配送は `RoutingControlDispatch` が node ごとの `ParamDispatch` を直接所有していた。
- `DispatchTraceAdapter` も `ParamDispatch` を所有し、唯一の report drain owner として receipt/observation を `ControlTrace` へ投影する設計だった。
- このため実配送を所有する dispatcher と trace evidence を所有する adapter が分離し、probe/trace evidence は production dispatcher と同じ ledger generation を参照できなかった。
- `SessionRoutingEngine` は probe lifecycle の `ProbeTraceBridge` と control surface の `RoutingControlDispatch` を別々に保持し、workspace へ渡す `ProbeTracePort` は bridge だけを見ていた。
- delivery status は generation/state を持つが `ControlTraceKey` を持たず、probe state も target と observed slot だけだった。

## 採用した責務境界

Coordinator 承認に従い、写像を app/workspace で重複実装せず、`RoutingControlDispatch` / `DispatchTraceAdapter` を所有する `synvelis-player` 側に統合する。`DispatchTraceAdapter` は引き続き唯一の node report drain owner とし、`RoutingControlDispatch` は adapter を介して bind/dispatch/observe/MIDI plan を実行する。

`ProbeTraceBridge` は probe lifecycle・binding ledger・RT event drain の owner のままとする。`record_probe`/`trace` だけは composition root で control surface の adapter へ解決する composite `ProbeTracePort` を介し、第二の dispatcher owner を作らない。

## SourceMap の利用

`RoutingControlDispatch::sync` は attach/sync 対象 generation に一致する `RoutingSourceMap` を要求し、`project_id`、committed `project_revision`、`graph_generation` を `TraceContext` として surface に pin する。SourceMap が無い generation には control surface を attach しない。これは trace context を caller input から推測しないための fail-closed である。

topology そのものの target→node 解決は、control model の persisted owner と `PluginBindingSession` の verified binding を authoritative source として再利用する。raw node/plugin parameter id から target を逆引きする写像は新設しない。

## 非対象

- `plugin_state.rs` と TIM-04 固有 tests（並行作業 lease）
- real GUI-L2 / pixel / input / OS 横断
- real plugin ABI EXT-L3 / 外部実機
- AudioLens 連携
- Inspector/Mixer の新規視覚表現（既存 delivery surface への投影に限定）
- internal strip/send target に対する plugin `ControlTrace` の捏造（存在しないものは `null` のまま）
