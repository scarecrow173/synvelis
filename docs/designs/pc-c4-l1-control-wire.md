---
id: "DESIGN-pcC4L1ControlWire01"
type: "design"
status: "approved"
title: "PC-C4 L1 syn.control wire design"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  references:
    - "evidence/sv101/pc-c4-l1-control-wire.jsonl"
---

# PC-C4 L1 `syn.control.*` wire design

## Wire cadence

immediate fast write の後に同じ op の tail で `ui_pump` を走らせると、automation/base evaluation が newer plan を installして write plan を置き換える。したがって op は有効な JSON を lower した後、write 前に `ui_pump` で control cadence を最新化し、その後で fast write を dispatch する。player/composition/engine の責務は変えない。

## Test architecture

`SynvelisApp` を `AppService`/`UiRuntime` へ移し、write/status/observe/negative case は `dispatch_op` のみを通す。engine handle は RT pump、ledger/PCM oracle、generation replacement に限定する。`SharedService` は integration test 間で helper を共有できないため test target 内に最小複製する。

## Observation honesty

engine-driven `observe_block` が scheduler receipt channel を先に消費するため、explicit observe の `receipts` は空でよい。success は last observed span/call window を wire input に使い、対象 target の `Dispatched` row を確認する。`test_gain` では `drain.param_reports=0` / `fed=0` が正直な状態であり、`Reported` row を合成しない。

## Oracle 分離

control ledger は frame projection evidence、PCM は value/domain evidence。sample-exact PCM timing は主張しない。wire write plain gain `0.5` は `input*1.0` → `input*0.5` で確認し、`input*0.25` 0 件を domain 混同 negative oracle とする。
