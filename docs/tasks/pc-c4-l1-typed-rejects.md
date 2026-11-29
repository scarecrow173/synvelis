---
id: "TASK-pcC4L1TypedReject01"
type: "task"
status: "approved"
title: "PC-C4 L1 typed reject matrix tasks"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  changes:
    added: []
    modified: []
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements:
    - "docs/plans/pc-c4-l1-typed-rejects.md"
  implemented-by:
    - "docs/impl/ir/pc-c4-l1-typed-rejects.md"
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/pc-c4-l1-typed-rejects.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "evidence/sv101/pc_c4_l1_typed_rejects.jsonl"
  defers: []
  deferred-by: []
---

# PC-C4 L1 typed reject matrix tasks

## 完了

- [x] `crates/synvelis-app/tests/pc_c4_l1_typed_rejects.rs` を追加。
- [x] VST3/CLAP `test_gain` を production L1 out-of-process route で駆動。
- [x] frame-base、foreign instance、instance/capability/graph pin、defunct、param
      mismatch、atomic batch、static catalog absence、unsupported means、queue full、
      stale plan、rebind instance mismatch を実装。
- [x] 2 target isolation oracle（A=PCM audible、B=independent control ledger）を実装。
- [x] `mise.toml` の `test-pc-c4-l1` を typed reject test 実行へ最小拡張。
- [x] production code への additive API 追加が不要であることを確認（binding.rs/host.rs
      非変更）。

## 完了処理

- [x] 全必須 verification lane を記録する。
- [x] evidence JSONL/MD を確定する。
- [x] commit、push、PR 作成。

## 後続 slice / gate

- [ ] read-only real fixture capability、dynamic parameter re-enumeration/removal。
- [ ] offline parity、RT noalloc/non-blocking、loop/seek/transport matrix。
- [ ] GUI、cross-consumer/AudioLens/f64/3OS/市販 plugin。
- [ ] docs index 整備（Coordinator 統合時）。
