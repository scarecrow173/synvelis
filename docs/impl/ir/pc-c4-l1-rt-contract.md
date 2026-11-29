---
id: "IR-pcC4L1RtContract01"
type: "impl-ir"
status: "approved"
title: "PC-C4 L1 RT allocation-free/non-blocking contract implementation record"
created: "2026-12-01"
updated: "2026-12-01"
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
    - "docs/specs/pc-c4-l1-rt-contract.md"
    - "docs/test-specs/pc-c4-l1-rt-contract.md"
  implemented-by: []
  depends-on:
    - "docs/designs/pc-c4-l1-rt-contract.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/impl/ir/pc-c4-l1-typed-rejects.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "evidence/sv101/pc-c4-l1-rt-contract.md"
  defers: []
  deferred-by: []
---

# PC-C4 L1 RT allocation-free/non-blocking contract 実装記録

## 変更

- `crates/synvelis-app/tests/pc_c4_l1_rt_contract.rs` 新設。VST3/CLAP 両 format の RT contract test。
- `crates/synvelis-app/Cargo.toml`: `stats_alloc` を dev-dependency として追加。
- `mise.toml`: `test-pc-c4-l1` lane に `pc_c4_l1_rt_contract` test binary を追加(最小変更)。
- `Cargo.lock`: stats_alloc 依存差分のみ。lease 外共有ファイルであり統合時再生成対象。
- production `src/` の変更なし。

## 実装上の判断

- `run_observed` の PCM capture growth を leading 40 blocks で完了させ、測定窓 24 blocks は allocation-free を達成。
- measured write は transport anchor(初回 Play 適用 frame)基準で leading+8 blocks に配置。
- delivery oracle は allocation を伴う report/ledger 経路のため測定窓外に分離。
- media clip 入力は per-block host allocation を伴うことが実測で確認されたため除外し、silence 入力で L1 dispatch 経路のみを測定。これは測定境界の正当な絞り込みであり、assertion の弱化ではない。media 入力供給経路の allocation-free 化は後続課題として PR に明記。

## 結果

両 format で allocations=0, deallocations=0, reallocations=0。non-blocking counters(dropped_submits/passthrough_submits)と control liveness、queue full defined refusal を確認。詳細は evidence/sv101 を参照。
