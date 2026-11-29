---
id: "PLN-pcC4L1RtContract01"
type: "plan"
status: "approved"
title: "PC-C4 L1 RT allocation-free/non-blocking contract plan"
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
  implemented-by:
    - "docs/impl/ir/pc-c4-l1-rt-contract.md"
  depends-on:
    - "docs/designs/pc-c4-l1-rt-contract.md"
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

# PC-C4 L1 RT allocation-free/non-blocking contract 計画

## スコープ

real ABI L1 production route の RT allocation-free / non-blocking contract evidence のみ。offline parity、read-only/dynamic removal、GUI、cross-consumer、loop/seek/transport matrix は後続 slice。

## ステップ

1. 最新 `origin/main` を取り込む(ruviform pin `ef848f5` 据置)。
2. `crates/synvelis-app/tests/pc_c4_l1_rt_contract.rs` を新設。VST3/CLAP matrix、production composition、stats_alloc 測定、non-blocking counters evidence。
3. `stats_alloc` を synvelis-app dev-dependency に追加。`mise run test-pc-c4-l1` lane に新 test binary を追加する最小変更。
4. docs chain と evidence/sv101 を整備。
5. 検証 lane 全件実行、コミット・push・日本語 PR(`Refs #101`)。

## 残件(後続 slice)

real ABI offline parity、read-only capability fixture、post-attach re-enumeration/removal、GUI 経路、cross-consumer CI/AudioLens、loop/seek/transport matrix、3OS、市販 plugin。media clip 入力供給経路の allocation-free 化。
