---
id: "DES-pcC4L1RtContract01"
type: "design"
status: "approved"
title: "PC-C4 L1 RT allocation-free/non-blocking contract design"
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
  implements: []
  implemented-by:
    - "docs/impl/ir/pc-c4-l1-rt-contract.md"
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/designs/pc-c4-l1-typed-rejects.md"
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

# PC-C4 L1 RT allocation-free/non-blocking contract 設計

## 測定方式

- 専用 integration test binary `crates/synvelis-app/tests/pc_c4_l1_rt_contract.rs` で `stats_alloc::INSTRUMENTED_SYSTEM` を process-global allocator として観測する。`stats_alloc` は dev-dependency に閉じ、production dependency に広げない。
- VST3/CLAP を同一 binary 内で `--test-threads=1` により逐次実行し、並列実行による測定汚染を防ぐ。
- warm-up(activation 2 blocks + paced 16 blocks)の後、`run_observed` 1 回の unpaced pump 内で leading 40 blocks を測定外とし、残り 24 blocks を測定窓とする。`run_observed` の PCM capture vector は prologue で成長するため、leading blocks で growth を完了させ、測定開始は growth 完了後とする。
- 測定 write は transport 上で leading edge + 8 blocks の位置に配置し、due dispatch が測定窓内に入るようにする。transport anchor は最初の Play を伴う oracle write の適用 frame から算出する。
- PCM capture・report drain は non-RT であり allocation を伴うため、allocation 測定窓の外に置く。control delivery は paced production run + control ledger の `Dispatched` observation を測定窓外で別途 oracle として確認する。

## non-blocking evidence

- bounded control queue: pre-activation inactive surface で 65 件目の write が `QueueFull` で defined refusal されること。
- bounded submit queue / late-or-missing child result: unpaced fixed-count pump で upstream audio counters の `dropped_submits(slot_busy)` と `passthrough_submits` が増加すること。wall-clock は使わない。
- control liveness: 上記 backpressure 中にも control write が `Delivered` を返し続けること。

## media 入力の排除理由

production media clip playback/prefetch 経路は block ごとに host allocation を伴う(実測 24 blocks で 24 allocations)。これは plugin dispatch 経路ではなく入力供給経路の性質であり、本 slice の対象外とするため、測定は silence 入力で行う。PCM gain oracle は claim せず、control ledger oracle で delivery を証明する。
