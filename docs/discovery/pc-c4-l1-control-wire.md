---
id: "DISC-pcC4L1ControlWire01"
type: "discovery"
status: "resolved"
title: "PC-C4 L1 syn.control wire discovery"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  references:
    - "evidence/sv101/pc-c4-l1-control-wire.jsonl"
---

# PC-C4 L1 `syn.control.*` wire discovery

## 調査結果

- 既存 real ABI test は production out-of-process L1 route を使うが、fast write は direct engine seam だった。
- 初回 wire 化で write observation が欠落した原因は、`op_control_fast_control` が immediate dispatch 後に `ui_pump` を実行し、automation/base evaluation の newer plan が write plan を RT block 到達前に置き換えていたことである。
- 現行 ruviform pin `f4d1334ef22af7b9781b27166c763512e8b1f44c` の `test_gain` は output parameter report を emit しない。`Reported`/`fed>0` は Unsupported であり、wire success は正直な `Dispatched` row で検証する。
- readonly、dynamic removal、offline parity、GUI 値変更、cross-consumer/AudioLens/3OS は外部 gate / 後続 slice。
