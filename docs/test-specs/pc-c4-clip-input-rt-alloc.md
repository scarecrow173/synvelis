---
id: "TSPEC-pcC4ClipInputRtAlloc01"
type: "test-spec"
status: "approved"
title: "PC-C4 clip input RT allocation diagnosis and measurement boundary test spec"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  implemented-by:
    - "docs/impl/ir/pc-c4-clip-input-rt-alloc.md"
  depends-on:
    - "docs/specs/pc-c4-clip-input-rt-alloc.md"
    - "docs/designs/pc-c4-clip-input-rt-alloc.md"
  verifies:
    - "docs/specs/pc-c4-clip-input-rt-alloc.md"
  references:
    - "evidence/sv101/pc-c4-l1-rt-contract-vst3.json"
    - "evidence/sv101/pc-c4-l1-rt-contract-clap.json"
---

# PC-C4 clip input RT allocation 診断・測定境界 テスト仕様

## 低レイヤ RT regression

対象: `crates/synvelis-player/tests/clip_input_rt.rs` の `rt_clip_player_prefetched_input_process_alloc_free`。

1. deterministic PCM16 WAV fixture を production import/verify pipeline で import し、`resolver::prepare` で production prefetch pipeline を構築する。
2. prefetch producer/decode は測定前に pump して ring を充填する。
3. production `ClipPlayer` を `RtRuntime` graph に install し、warm 4 blocks の後 measured 16 blocks で allocations/deallocations/reallocations = 0 を assert する。
4. `PlaybackStats.written` が warm+measured 全 frame に一致し、underrun=0、出力が finite/nonzero であることを確認し、silence/no-op の false pass を防ぐ。

## L1 RT contract

対象: `crates/synvelis-app/tests/pc_c4_l1_rt_contract.rs` の VST3/CLAP ignored tests。

1. constant stereo media(32,768 frames)を import し、lane へ frame 0 から full length の clip を配置する。
2. production composition/out-of-process L1 route で real ABI `test_gain` を起動する。
3. activation/warm-up/paced oracle で ring を充填し、unpaced 64-block run の末尾 24 blocks を allocation measured window とする。test fixture ring は 80 blocks。
4. measured window で allocations/deallocations/reallocations = 0。
5. measured 24 blocks は全て non-silent clip input/passthrough、silent=0。PCM gain oracle は late-result passthrough のため claim しない。
6. control delivery oracle は paced production run + control ledger `Dispatched` で測定窓外に確認する。
7. bounded queue/full、late/missing child result、control liveness は既存の upstream audio counters/defined refusal evidence を維持する。
