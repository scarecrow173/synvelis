---
id: "DES-pcC4ClipInputRtAlloc01"
type: "design"
status: "approved"
title: "PC-C4 clip input RT allocation diagnosis and measurement boundary design"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  implemented-by:
    - "docs/impl/ir/pc-c4-clip-input-rt-alloc.md"
  depends-on:
    - "docs/designs/pc-c4-l1-rt-contract.md"
  related:
    - "docs/designs/pc-c4-l1-rt-contract.md"
---

# PC-C4 clip input RT allocation 診断・測定境界 設計

## 目的

Issue #101 の partial slice として、media clip 入力供給がある production RT pump で観測された block ごとの host allocation(先行 evidence: 24 measured blocks / 24 allocations)の責務境界を特定する。synvelis 所有なら修正し、PC-C4 L1 RT contract の測定境界を silence 入力から clip-fed 入力へ拡張する。ruviform の非 RT producer/decode 側の allocation は RT consumer の allocation-free 証明へ混入させない。

## 診断設計

低レイヤ regression `crates/synvelis-player/tests/clip_input_rt.rs` は production `ClipPlayer` と production `PrefetchConsumer` を `RtRuntime::process` に接続する。prefetch ring は測定前に充填し、測定窓では producer/decode pump を実行しない。これにより非 RT decode/producer を除いた RT clip consumption 単独で allocation を再現できる。

修正前の診断では warm 後 16 blocks で allocations=16, deallocations=16, bytes_allocated=512 を観測した。1 block あたり 32 bytes で、stereo `Vec<&mut [f32]>`(2 本の fat pointer)の heap allocation/deallocation に一致する。発生箇所は synvelis `ClipPlayer` の fill view 生成であり、ruviform の RT `PrefetchConsumer::fill` ではない。

## 修正設計

`ClipPlayer` の `probe_one`/`drain_inflight`/`fill_window` で毎回構築していた `Vec<&mut [f32]>` を、固定容量 inline array `[&mut [f32]; MAX_FILL_CHANNELS]` を返す `fill_views` に置き換える。channel 数 prefix だけを `PrefetchConsumer::fill` へ渡し、未使用要素は露出しない。上限は upstream speaker-mask contract の `u32` bit 数に合わせる。self-referential な `&mut` 保存は行わず、各 fill 呼出し内だけ有効な stack 上の view array とする。

## L1 測定境界

`pc_c4_l1_rt_contract` は constant stereo media import + clip placement を project に追加し、production composition/routing/plugin route を通して clip-fed input を測定する。測定窓には RT `ClipPlayer` input feeding、routing RT process、plugin control consumption/due dispatch、L1 submit/result leg、activation observation を含める。media decode/prefetch producer pump は upstream contract 上 non-RT であり、測定窓には含めない。

unpaced 64-block run 全体を clip-fed に保つため、test fixture の prefetch ring を 80 blocks に拡大し、activation/warm-up/paced oracle で事前充填する。これは測定 geometry であり、production `ClipPlayer` RT path の置換や RT 契約の緩和ではない。測定窓内で producer pump を実行しないことは allocation の隠蔽ではなく、non-RT producer と RT consumer の責務境界を明示する分離である。
