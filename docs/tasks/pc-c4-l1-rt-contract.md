---
id: "TSK-pcC4L1RtContract01"
type: "tasks"
status: "approved"
title: "PC-C4 L1 RT allocation-free/non-blocking contract task record"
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
    - "docs/plans/pc-c4-l1-rt-contract.md"
  implemented-by:
    - "docs/impl/ir/pc-c4-l1-rt-contract.md"
  depends-on: []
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

# PC-C4 L1 RT allocation-free/non-blocking contract タスク記録

- [x] production composition 経路での VST3/CLAP test_gain 起動
- [x] stats_alloc による allocation 測定窓の確立(warm-up/leading/measured 分離)
- [x] allocations/deallocations/reallocations = 0 の達成(両 format)
- [x] bounded queue/full、late/missing child result、control liveness の counter evidence
- [x] control delivery oracle(paced production run + control ledger `Dispatched`)
- [x] `mise run test-pc-c4-l1` lane への組込み
- [x] evidence/sv101 machine-readable + 人間向け evidence
- [ ] docs index 更新(Coordinator が統合時に整備)

## 調査で判明した測定境界上の注意

- `SessionRoutingEngine::run_observed` は PCM capture vector を prologue で growth するため、測定開始は growth 完了後の leading blocks 以降に置く必要があった。
- media clip playback は block ごとに host allocation を伴うため、L1 dispatch 測定からは除外した。
