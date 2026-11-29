---
id: "PLAN-pcC4L1TypedReject01"
type: "plan"
status: "approved"
title: "PC-C4 L1 typed reject matrix plan"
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
    - "docs/specs/pc-c4-l1-typed-rejects.md"
    - "docs/designs/pc-c4-l1-typed-rejects.md"
  implemented-by:
    - "docs/tasks/pc-c4-l1-typed-rejects.md"
    - "docs/impl/ir/pc-c4-l1-typed-rejects.md"
  depends-on:
    - "docs/designs/pc-c4-l1-typed-rejects.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references: []
  defers: []
  deferred-by: []
---

# PC-C4 L1 typed reject matrix plan

1. 既存 real ABI binding harness と fake fixture matrix の reject 語彙を対応づける。
2. `pc_c4_l1_typed_rejects.rs` に VST3/CLAP integration test を追加し、production
   composition から得た real L1 control handle で binding/dispatch matrix を実行する。
3. same raw param id を持つ 2 instance + sacrificial frame-base instance を用意し、
   ledger/PCM の independent target isolation oracle を実装する。
4. rebind/generation/instance pin、stale plan、queue full、unsupported boundary を実装する。
5. `test-pc-c4-l1` lane が既存 real ABI test と typed reject test の両方を実行するよう
   最小拡張する。
6. canonical lane出力から JSONL evidence を抽出し、人間向け verification note に残件と
   Unsupported boundary を記録する。
7. 必須 mise lane を実行し、失敗は scope 内なら修正、scope 外なら証拠付きで分類する。

## 検証計画

正規証拠は mise task。直接 cargo 実行は補助証拠。docs index は Worker では更新せず、
Coordinator 統合時整備に残す。
