---
id: "TASK-pcC4L1ControlWire01"
type: "task"
status: "approved"
title: "PC-C4 L1 syn.control wire tasks"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  references:
    - "evidence/sv101/pc-c4-l1-control-wire.jsonl"
---

# PC-C4 L1 `syn.control.*` wire tasks

## 完了

- [x] real ABI fixture で fast write を `UiRuntime::dispatch_op("syn.control.fast_control")` 経由に変更。
- [x] `op_control_fast_control` の pump/write ordering を修正。
- [x] `status`/`observe` success evidence と generation mismatch/malformed/unknown processor fail-closed を追加。
- [x] malformed fields、unsupported means、unbound target の wire typed evidence を追加。
- [x] wrong-target observations 0、ledger projection、PCM oracle、stale generation evidence を維持。
- [x] `evidence/sv101/pc-c4-l1-control-wire.jsonl` を作成。

## 後続 / gate

- [ ] output parameter report を emit する real fixture で `Reported`/`fed>0` を検証。
- [ ] readonly、dynamic removal、offline parity、GUI、cross-consumer/AudioLens/3OS。
- [ ] docs index は Coordinator が統合時に整備。
