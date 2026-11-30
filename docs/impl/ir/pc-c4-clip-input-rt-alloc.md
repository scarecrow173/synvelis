---
id: "IR-pcC4ClipInputRtAlloc01"
type: "impl-ir"
status: "approved"
title: "PC-C4 clip input RT allocation diagnosis and measurement boundary implementation record"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  implements:
    - "docs/specs/pc-c4-clip-input-rt-alloc.md"
    - "docs/test-specs/pc-c4-clip-input-rt-alloc.md"
  depends-on:
    - "docs/designs/pc-c4-clip-input-rt-alloc.md"
  references:
    - "evidence/sv101/pc-c4-clip-input-rt-alloc.md"
---

# PC-C4 clip input RT allocation 診断・測定境界 実装記録

## 変更

- `crates/synvelis-player/src/processor.rs`: `fill_views` を追加し、`ClipPlayer` の RT fill paths で heap `Vec<&mut [f32]>` を作らないようにした。channels 上限は upstream speaker-mask `u32` bit 数に揃え、constructor で fail-fast に検査する。
- `crates/synvelis-player/tests/clip_input_rt.rs`: production import/prefetch/ClipPlayer/RtRuntime を使う低レイヤ allocation regression を追加。
- `crates/synvelis-app/tests/common/tim03_l1.rs`: explicit frame count の constant stereo import helper を追加。既存 default helper の frame 数は変更しない。
- `crates/synvelis-app/tests/pc_c4_l1_rt_contract.rs`: project へ constant stereo clip を配置し、clip-fed measurement boundary schema v2 を導入。prefetch ring 80 blocks は測定 fixture geometry として evidence に明記。
- `evidence/sv101/pc-c4-l1-rt-contract-{vst3,clap}.json`: schema v2 の machine-readable evidence を更新。
- `evidence/sv101/pc-c4-clip-input-rt-alloc.{md,json}`: diagnosis/fix/boundary evidence を追加。

## root cause

修正前は `ClipPlayer::fill_window` が block ごとに `Vec<&mut [f32]>` を heap allocation し、drop で deallocation していた。同じ shape が `probe_one` と `drain_inflight` にも存在した。低レイヤ診断は measured 16 blocks で allocations=16/deallocations=16/bytes=512 を観測し、1 block 32 bytes(stereo fat-pointer pair)と一致した。ruviform RT consumer 側ではなく synvelis 所有であると分類した。

## 結果

修正後、低レイヤ regression は measured 16 blocks で allocations/deallocations/reallocations = 0。L1 VST3/CLAP 両 format は clip-fed measured 24 blocks で allocations/deallocations/reallocations = 0、measured block 24/24 non-silent、silent=0。producer/decode pump は upstream contract に従い non-RT 測定境界外。
