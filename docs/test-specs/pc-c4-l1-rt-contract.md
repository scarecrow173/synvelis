---
id: "TSPEC-pcC4L1RtContract01"
type: "test-spec"
status: "approved"
title: "PC-C4 L1 RT allocation-free/non-blocking contract test spec"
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
  depends-on:
    - "docs/specs/pc-c4-l1-rt-contract.md"
    - "docs/designs/pc-c4-l1-rt-contract.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/pc-c4-l1-typed-rejects.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies:
    - "docs/specs/pc-c4-l1-rt-contract.md"
  verified-by: []
  references:
    - "evidence/sv101/pc-c4-l1-rt-contract-vst3.json"
    - "evidence/sv101/pc-c4-l1-rt-contract-clap.json"
  defers: []
  deferred-by: []
---

# PC-C4 L1 RT allocation-free/non-blocking contract テスト仕様

## 対象

`crates/synvelis-app/tests/pc_c4_l1_rt_contract.rs`
- `rt_pc_c4_l1_vst3_allocation_free_nonblocking_contract`
- `rt_pc_c4_l1_clap_allocation_free_nonblocking_contract`

両 test は `--ignored` 付き・`--test-threads=1` で canonical lane `mise run test-pc-c4-l1` から逐次実行される。

## 検証項目

1. production composition (`compose_routing_engine_with_out_of_process` family) で real ABI test_gain を起動し activation generation を確認。
2. pre-activation inactive surface で queue probe: 64 件 accepted queued、65 件目が `QueueFull` defined refusal。
3. warm-up 後、unpaced `run_observed` 内の measured window (24 blocks) で allocations/deallocations/reallocations がすべて 0。
4. measured write の due dispatch が測定窓内に入るよう transport position を配置。
5. unpaced stress pump で `dropped_submits` / `passthrough_submits` counters が増加(late/missing child result substitution と busy-slot/full try_push refusal)。
6. backpressure 中の control write が `Blocked` にならない(control liveness)。
7. paced production run + control ledger で別 write が `Dispatched` に到達(delivery oracle、allocation 測定窓外)。
8. silence 入力の measured PCM が全 block で silence/defined substitution のみ。

## Pass 根拠にしないもの

wall-clock 閾値、timeout 内完了、ruviform upstream test の Pass、fake/in-process fixture の成功。
