---
id: "IMPL-pcC4L1TypedReject01"
type: "impl"
status: "approved"
title: "PC-C4 L1 typed reject matrix implementation record"
created: "2026-11-29"
updated: "2026-11-29"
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
    - "docs/plans/pc-c4-l1-typed-rejects.md"
  implemented-by: []
  depends-on:
    - "docs/designs/pc-c4-l1-typed-rejects.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/pc-c4-l1-typed-rejects.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "evidence/sv101/pc_c4_l1_typed_rejects.jsonl"
    - "evidence/sv101/pc-c4-l1-typed-rejects.md"
  defers: []
  deferred-by: []
---

# PC-C4 L1 typed reject matrix implementation record

## 実装内容

- `crates/synvelis-app/tests/pc_c4_l1_typed_rejects.rs` を新設し、VST3/CLAP の real ABI
  L1 typed reject matrix を実装した。
- production composition `compose_routing_engine_with_out_of_process` だけを使い、
  in-process/fake/mock dispatch は使わない。
- 初期 project の depth-source cycle により automatic control surface attach を typed
  `ControlCycle` failure にし、consume されなかった production one-shot controls を
  public `take_processor_control` seam から取得する。test-only backdoor や production
  additive API は追加していない。
- `PluginBindingSession` / `ParamDispatch` の pin validation、atomic staging、real node
  queue full、production rebind instance authority、stale `EvalPlan` を検証する。
- target A（PCM audible）と target B（same raw param id の independent control ledger）
  による positive isolation oracle を実装した。
- `mise.toml` の `test-pc-c4-l1` は runner build + 既存 real ABI binding test + typed
  reject test を実行する最小構成へ拡張した。

## 実測サマリ

canonical `mise run test-pc-c4-l1`（Windows, exit 0）では、既存 real ABI binding test
2/2 と typed reject test 2/2 が pass した。typed reject matrix では両 format とも、
frame-base mismatch、foreign instance、forged instance pin、capability/graph generation
drift、defunct record、param mismatch、atomic batch、static catalog absence、unsupported
means、queue full、stale plan、rebind old record instance mismatch が typed reject になった。

positive isolation oracle では VST3/CLAP とも correct write 後に PCM が unity gain から
half gain へ遷移し、reject gain 1.32 相当は 0 sample、cross-target/reject value ledger
observation は 0 件だった。rebind では instance id が更新され、旧 record は新 instance
session で `InstanceMismatch` になった。

## 判断記録

- `DispatchStage::Dispatched` は endpoint acknowledgement ではなく plan×span projection
  として扱う。PCM は value/law evidence、frame projection は control ledger evidence。
- read-only capability は `test_gain` に存在しないため Unsupported。捏造 catalog はしない。
- dynamic post-attach removal は host re-enumeration API がないため Unsupported。実装した
  `ParamRemoved` は real static catalog absence の vocabulary evidence として区別する。
- queue full は fast-control wrapper の outer queue ではなく、real L1 node control queue を
  production `TransportCommand` request で満たして観測する。
- rebind 後の supplemental write は staging acceptance のみを主張し、delivery とは呼ばない。

## 参照

- machine evidence: `evidence/sv101/pc_c4_l1_typed_rejects.jsonl`
- verification: `evidence/sv101/pc-c4-l1-typed-rejects.md`

## 残件

read-only fixture capability、dynamic removal、offline parity、RT noalloc/non-blocking、
loop/seek/transport matrix、GUI、cross-consumer/AudioLens/f64/3OS/市販 plugin、docs index
整備（Coordinator）。
