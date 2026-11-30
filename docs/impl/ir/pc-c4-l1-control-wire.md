---
id: "IMPL-pcC4L1ControlWire01"
type: "impl-ir"
status: "approved"
title: "PC-C4 L1 syn.control wire implementation record"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  references:
    - "evidence/sv101/pc-c4-l1-control-wire.jsonl"
---

# PC-C4 L1 `syn.control.*` wire implementation record

## 変更

- `crates/synvelis-app/src/ui_ops.rs`: `syn.control.fast_control` で control cadence pump を immediate write の前へ移動し、write 後 pump の automation/base plan が write plan を置き換える問題を修正。
- `crates/synvelis-app/tests/pc_c4_l1_real_abi_binding.rs`: `AppService`/`UiRuntime` wire driver を追加し、fast write/status/observe/negative evidence を wire JSON入力から実行。
- automation region は beat 1 以降に限定し、beat 0 の write前 baseline pump が authored automation valueを混入しないようにした。base evaluation は production semanticsどおり残る。
- `evidence/sv101/pc-c4-l1-control-wire.jsonl` を追加。

## 実測に基づく判断

- fast write: VST3/CLAP とも wire outcome `delivered`、ledger `call_start=1280, frame_offset=132`、position frame 900。
- automation oracle: `call_start=5376, frame_offset=36`、position frame 4900。
- PCM oracle: unity block が half blockより先、wrong quarter blocks 0。
- explicit observe success row は最新 ledger row（automation value 0.375）の `dispatched`。engine-driven observationが scheduler receipts を先に drain するため receipts は空。
- drain は attached/drained だが `param_reports=0`、`reported=0`、`fed=0`。fixture capability limitationであり、`Reported`成功を主張しない。

## 残件

output-report capable fixture、readonly/dynamic removal/offline parity/GUI/cross-consumerは後続 gate。docs indexはCoordinator統合時整備。
