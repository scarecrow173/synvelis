---
id: "SPEC-pcC4L1RtContract01"
type: "spec"
status: "approved"
title: "PC-C4 L1 RT allocation-free/non-blocking contract spec"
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
    - "docs/designs/pc-c4-l1-rt-contract.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/pc-c4-l1-typed-rejects.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/pc-c4-l1-rt-contract.md"
  references:
    - "evidence/sv101/pc-c4-l1-rt-contract-vst3.json"
    - "evidence/sv101/pc-c4-l1-rt-contract-clap.json"
  defers: []
  deferred-by: []
---

# PC-C4 L1 RT allocation-free/non-blocking contract 仕様

## 位置づけ

Issue #101 (PLUG-C4) の partial slice。real ABI L1 production route における RT allocation-free / non-blocking contract の Synvelis consumer evidence に限定する。Issue #101 全体の完了宣言ではない。

## 要件

1. VST3/CLAP の ruviform `test_gain` を production composition の out-of-process hosting 経路 (`compose_routing_engine_with_out_of_process` 系) で起動する。in-process factory・fake plugin・mock dispatch の成功を evidence にしない。
2. warm-up 後の steady-state で、production の control 消費 / due parameter event dispatch / L1 submit-result leg / RT process pump について、host process の allocations = 0 かつ deallocations = 0 を専用 test binary で計測する。
3. bounded queue/full、late または missing child result、control liveness について、wall-clock 閾値を Pass 根拠にせず、upstream audio counters、defined refusal、bounded call evidence で検証する。
4. 上記観測は Synvelis production route 上で行い、ruviform upstream test の Pass を転用しない。

## 測定境界

- 含む: `RoutingEngine` の RT process pump、plugin node の control 消費と due parameter event dispatch、host caller スレッド上の L1 submit/result leg、routing activation observation。
- 含まない: artifact staging・child process spawn・project composition・control batch authoring・test PCM capture・non-RT report draining・media decode/prefetch producer pump と clip 入力供給。
- media clip 再生経路は block ごとに host allocation を伴うことが計測で確認されたため、本 slice では silence 入力を用い、L1 dispatch 経路のみを測定対象とする。media 入力供給経路の allocation-free 化は本 slice の非対象。

## 非対象

offline parity、read-only/dynamic parameter removal、GUI、cross-consumer/AudioLens、loop/seek/transport matrix、3OS、市販 plugin、production composition/control surface の変更、ruviform pin bump。
