# SV-GPUI-02 same-instance editor host 設計

## 目的

production composition が所有する `PluginHost` と、`PluginDock` が要求する editor-host seam を 1 つの adapter に固定する。`StablePluginInstanceId` から独立した host、独立した resolver、数値一致による handle 生成は作らない。

## 責務境界

- `Project::plugin_instances` は永続化された stable identity の唯一の権威である。
- `SessionRoutingEngine` の latest published generation と `plugin_state_handles(generation)` は、その generation に生きている processor → host handle endpoint の権威である。
- composition 内の shared `PluginHost` cell は handle の liveness と editor command routing の権威である。
- `SameInstancePluginEditorHost` はこれらを順に照合するだけで、identity を発行しない。
- `PluginDock`、lease redemption、session state machine、NativeSlotProjection の既存責務は変更しない。

## 解決契約

1. stable id が project の `plugin_instances` に存在しなければ `UnknownInstance`。
2. entry はあるが processor 不在、binding 不一致、`capability_revision` を含む authored identity drift、published generation 不在、same-processor endpoint 不在、または host 側 generation check 不成立なら `Unavailable`。
3. すべて一致した場合だけ、その endpoint の `PluginHandle` を返す。

この判定は `resolve_same_instance` に集約し、engine/host の borrow shape から分離する。これにより matching live endpoint、unknown id、missing/foreign endpoint、generation-retired handle、identity drift の fail-closed matrix を deterministic unit test で固定できる。

context-free な legacy `resolve` は production adapter では常に `None` とする。project を伴わない解決は authored identity と generation を証明できないためである。

## editor ops

editor command は同じ shared `PluginHost` cell 経由で `HostCommand` に変換する。L0 slot は docked open/reattach を許し、L1 slot は現行 ruviform pin の構造制約どおり floating-only とし、`Docked` と reattach は lease redeem 前に `Unsupported` で拒否する。focus target/popup verb は同じ composite command surface に委譲する。queued plugin→host GUI request drain は現行 pin の composite `PluginHost` が unified surface を vend しないため、空 drain を偽装せず `Unsupported` の defined refusal とする。これらは real Native Dock Pass ではなく、headless/in-process の defined refusal/capability evidence である。

## 除外事項

real OS window、real child HWND、pixel/input/IME/popup、PD-01〜07 verdict、市販 plugin、AU 実GUI受入、production scanner/loader の一般対応は本 slice の対象外である。
