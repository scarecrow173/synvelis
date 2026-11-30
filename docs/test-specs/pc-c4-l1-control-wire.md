---
id: "TSPEC-pcC4L1ControlWire01"
type: "test-spec"
status: "approved"
title: "PC-C4 L1 syn.control wire test spec"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  references:
    - "evidence/sv101/pc-c4-l1-control-wire.jsonl"
---

# PC-C4 L1 `syn.control.*` wire test spec

## Cases

- `pc_c4_l1_vst3_real_abi_binding`
- `pc_c4_l1_clap_real_abi_binding`

正規実行は `mise run test-pc-c4-l1`。artifact-dependent real ABI lane であり `--test-threads=1` で実行する。

## Pass conditions

1. `syn.control.fast_control` が JSON wire input から `delivered` を返す。
2. fast write ledger が `Dispatched`、`position=900`、`frame_offset=132`、`call_start + frame_offset` で transport anchor 込み write frameを再構成する。
3. PCM oracleで `input*1.0` が `input*0.5` より先、`input*0.25` が 0 件。
4. `status` が generation/active generation/frame base/surface/tick/drain/observe span を実値で返す。
5. `observe` が対象 target の `dispatched` または `reported` row を返す。現行 fixture では `dispatched`、`fed=0`。`receipts` は drain-once contract により空でよい。
6. malformed params は `invalid_params`、unknown/stale/mismatched generation は `service_error`、unsupported means/unbound target は typed `blocked`。
7. wrong-target observations は 0。

## Unsupported / NotRun

`test_gain` が output parameter reportを emitしないため `Reported`/`fed>0` real fixture success は Unsupported。readonly、dynamic removal、offline parity、GUI、cross-consumer/AudioLens/3OSは本 laneの Pass条件にしない。
