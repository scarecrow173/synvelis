---
id: "TSK-pcC4ClipInputRtAlloc01"
type: "tasks"
status: "approved"
title: "PC-C4 clip input RT allocation diagnosis and measurement boundary task record"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  implements:
    - "docs/plans/pc-c4-clip-input-rt-alloc.md"
  implemented-by:
    - "docs/impl/ir/pc-c4-clip-input-rt-alloc.md"
  references:
    - "evidence/sv101/pc-c4-clip-input-rt-alloc.md"
---

# PC-C4 clip input RT allocation 診断・測定境界 タスク記録

- [x] 修正前の低レイヤ clip-fed RT regression で 16 blocks / 16 allocations / 16 deallocations を再現
- [x] root cause を synvelis `ClipPlayer` の per-fill `Vec<&mut [f32]>` heap allocation と特定
- [x] `probe_one`/`drain_inflight`/`fill_window` の view 生成を non-allocating inline array へ修正
- [x] 低レイヤ regression で warm steady-state allocations/deallocations/reallocations = 0 を確認
- [x] `pc_c4_l1_rt_contract` を constant stereo clip input へ拡張
- [x] VST3/CLAP 両 format で measured 24 blocks の host allocations/deallocations/reallocations = 0 を確認
- [x] measured 24 blocks すべて non-silent clip input/passthrough、silent 0 件を確認
- [x] machine-readable JSON evidence (`schema pc-c4-l1-rt-contract/v2`) を更新
- [ ] docs index 更新(Coordinator が統合時に整備)

## 診断上の注意

修正前 regression の観測値は 16 blocks で allocations=16, deallocations=16, bytes_allocated=512 であった。1 block 32 bytes は stereo channel view vector と一致し、先行 L1 evidence の 24 blocks / 24 allocations と同じ 1 allocation/block 性質を示す。
