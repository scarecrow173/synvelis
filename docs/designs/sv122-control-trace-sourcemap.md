---
id: "DESIGN-sv122ctltrace0001"
type: "design"
status: "approved"
title: "sv122 CTL-02 SourceMap/ControlTrace 統合設計"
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
  implements:
    - "docs/specs/sv122-control-trace-sourcemap.md"
  implemented-by: []
  depends-on:
    - "docs/discovery/sv122-control-trace-sourcemap.md"
    - "docs/designs/sf-03-map-semantic-runtime-mapping-design.md"
    - "docs/designs/pc-c3-control-trace-design.md"
    - "docs/designs/sf-04-slice2-controlsession-probe-trace-design.md"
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
    - "crates/synvelis-player/src/trace.rs"
    - "crates/synvelis-player/src/routing_control.rs"
    - "crates/synvelis-app/src/engine.rs"
  defers: []
  deferred-by: []
---

# sv122 CTL-02 SourceMap/ControlTrace 統合設計

## 全体構造

```text
ProjectSession / workspace
  └─ ProbeTracePort（trait）
       └─ SessionProbeTracePort（app composition root）
            ├─ ProbeTraceBridge       … probe request/capture/drain owner
            └─ RoutingControlDispatch … control dispatch/trace owner
                  └─ NodeSurface
                       └─ DispatchTraceAdapter（唯一の drain owner）
                            └─ ParamDispatch
```

## DispatchTraceAdapter の能力拡張

adapter は `ParamDispatch` を private に保持したまま、production control path が必要とする操作だけを narrow delegate する。

- bind/revalidate/invalidate（session pin validation 経路を含む）
- ordinary/session/transport-generation 明示 dispatch
- MIDI install/clear・musical refresh
- control handle・frame base・last plan/staged MIDI access
- `observe_cycle` は `DispatchCycle` を返し、ledger projection を一度だけ行う

parameter plan を install する成功経路では configured/prepared evidence を記録する。MIDI-only replacement でも upstream ledger が preserved parameter events を新 revision で記録し直すため、correlation window だけは更新する。これをしないと preserved event が偽の `Expired` になる。

`ProcessBoundarySession` は既存 API が `&mut ParamDispatch` を要求するため、adapter は crate-private boundary seam を持つ。成功した plan generation は呼び出し側で `note_external_plan_revision` に必ず戻し、window 更新を bypass しない。

## RoutingControlDispatch の所有変更

`NodeSurface` は `ParamDispatch` ではなく `DispatchTraceAdapter` を持つ。attach 時に adapter を作り、`sync` では対象 generation に一致する SourceMap から `TraceContext` を作る。

- SourceMap 不在/世代不一致: `ControlDispatchError::SourceMap` で fail-closed
- same-generation refresh: SourceMap context を再取得し adapter context も更新
- observation: surface に pin した context を渡す
- trace read: persisted `ParameterTargetId` でのみ引く

## Composite ProbeTracePort

`SessionRoutingEngine::with_probe_port` は `RefCell` borrow を 1 回だけ行い、bridge と dispatch を分解して composite port に渡す。workspace/op は lifecycle でも trace でもこの port を使う。bridge-only の compare API だけは従来どおり `with_probe_bridge` を使う。

`record_probe` は target の verified binding または既存 trace を持つ node adapter へだけ記録する。`trace`/`traces` は adapter が持つ実 trace を返し、bridge の空 adapter を代わりに見せない。

## Delivery/projection への投影

`ControlDeliveryStatus.trace_key` は display evidence であり、delivery state の authority ではない。app は status 解決の最後に engine から現在の key を引き、wire では tagged `project_id`/`parameter_target_id`、raw project revision、control plan/graph/transport/clock/loop generation、evaluation position ticks + time base を構造化して出す。

probe state の trace row にも同じ key を追加する。observed slot の `Missing/Disabled/Lost/Measuring` vocabulary は既存実装を再利用する。

## 失敗・欠損の扱い

- SourceMap 不在: attach しない
- unbound target: trace key `null`、typed `unbound_target` を保持
- unrouted probe: `false`、visible drop
- evidence なし: `null`/empty、`Missing` slot を推測で `Present` にしない
- blocked/stale: trace key の有無で state を上書きしない

## 代替案と却下理由

app/workspace 側に target→adapter 写像を重複実装する案は、raw routing detail を上位へ漏らし、player の single drain owner 契約を崩すため却下した。`ParamDispatch` 全体を公開 mutable access する案は ledger honesty を bypass できるため却下し、必要操作の narrow delegate とした。
