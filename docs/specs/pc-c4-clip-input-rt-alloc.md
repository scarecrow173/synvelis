---
id: "SPEC-pcC4ClipInputRtAlloc01"
type: "spec"
status: "approved"
title: "PC-C4 clip input RT allocation diagnosis and measurement boundary spec"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  implemented-by:
    - "docs/impl/ir/pc-c4-clip-input-rt-alloc.md"
  depends-on:
    - "docs/designs/pc-c4-clip-input-rt-alloc.md"
    - "docs/specs/pc-c4-l1-rt-contract.md"
  verified-by:
    - "docs/test-specs/pc-c4-clip-input-rt-alloc.md"
  references:
    - "evidence/sv101/pc-c4-clip-input-rt-alloc.md"
    - "evidence/sv101/pc-c4-l1-rt-contract-vst3.json"
    - "evidence/sv101/pc-c4-l1-rt-contract-clap.json"
---

# PC-C4 clip input RT allocation 診断・測定境界 仕様

## スコープ

Issue #101 全体ではなく、PC-C4 L1 RT contract の clip-fed measurement boundary slice。Issue #101 は close しない。

## 要件

1. production media clip playback/prefetch 入力供給経路で発生する per-block host allocation を `stats_alloc` とコード診断で synvelis / ruviform / 未確定へ分類する。
2. synvelis 所有なら lease 内で修正する。RT callback に allocation/blocking を追加する修正、RT 契約を緩める修正、測定窓をずらして見せかける修正は禁止。
3. 修正後、VST3/CLAP 両 format で clip-fed input を含む warm steady-state measured window の host allocations/deallocations/reallocations が 0 であることを実測する。
4. media decode/prefetch producer pump は non-RT として測定境界外に明記する。RT consumer の allocation-free 証明へ producer/decode allocation を混入させない。
5. 既存の L1 typed rejects/real ABI binding、RT tests、non-blocking evidence を弱めない。

## 測定境界

含む:
- `RoutingEngine` RT process pump
- production `ClipPlayer` による prefetched media input feeding
- plugin node control consumption / due parameter event dispatch
- host caller thread 上の L1 submit/result leg
- routing activation observation

含まない:
- artifact staging、child process spawn、project composition/plugin instantiation
- control batch authoring、non-RT fast_control plan construction
- test PCM capture allocation、report drain、JSON evidence writing
- media decode および prefetch producer pumping(non-RT)

PCM gain oracle は unpaced L1 measurement が legitimate な late-result passthrough を exercise するため claim しない。代わりに measured 24 blocks すべてが non-silent clip input/passthrough であり silent block が 0 件であることを PCM presence oracle として記録し、control delivery は paced control ledger oracle で検証する。
