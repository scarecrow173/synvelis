---
id: "SPEC-pcC4L1TypedReject01"
type: "spec"
status: "approved"
title: "PC-C4 L1 typed reject matrix spec"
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
  implements: []
  implemented-by:
    - "docs/designs/pc-c4-l1-typed-rejects.md"
  depends-on:
    - "docs/specs/pc-c4-l1-real-abi-binding.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/pc-c4-02-plugin-instance-binding.md"
  refines: []
  refined-by: []
  derives-from:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  derived-by: []
  verifies: []
  verified-by:
    - "docs/test-specs/pc-c4-l1-typed-rejects.md"
  references:
    - "evidence/sv101/pc_c4_l1_typed_rejects.jsonl"
  defers: []
  deferred-by: []
---

# PC-C4 L1 typed reject matrix spec

## 目的

rf#630 `test_gain` VST3/CLAP を production composition の L1 out-of-process route から
ロードし、PC-C4-02 typed reject vocabulary、wrong-target delivery 0、generation /
instance pin correctness を real ABI evidence として検証する。

## Scope

- foreign instance / same raw `ParamId(0)`、forged instance pin。
- foreign `TimeBase` / frame-base mismatch。
- capability generation drift、graph generation drift、defunct binding record。
- atomic batch rejection と partial staging 0。
- static catalog absence による `ParamRemoved` vocabulary。
- unsupported write means、real bounded node queue full。
- production rebind による新しい `StablePluginInstanceId`、replacement graph generation、
  旧 record の `InstanceMismatch`。
- stale `EvalPlan` rejection。
- 2 つの独立 target による positive isolation oracle。target A は PCM audible、target B は
  同じ raw param id を持つ independent control-ledger target。
- fake fixture `pc_c4_binding.rs` の reject 語彙との対応関係。

## Out of Scope

- automatic control surface 自体の結合証明、GUI、native dock。
- read-only parameter を持たない fixture に対する捏造 catalog。
- dynamic post-attach parameter re-enumeration/removal。
- RT noalloc/non-blocking 計測、offline parity、loop/seek/transport matrix。
- upstream gap 解消、cross-consumer/AudioLens/f64/3OS/市販 plugin。

## Acceptance Criteria（この slice）

1. 両 format で production L1 route の real control handle に対し、上記 reject case が
   typed error を返し、reject 前後で plan staging が発生しない。
2. same raw param id を持つ別 instance へ誤配送されず、正しい target だけが ledger/PCM
   oracle で観測される。
3. rebind で新しい stable/persisted instance id が発行され、旧 record が新 instance に
   対して `InstanceMismatch` になる。
4. capability generation、graph generation、stale `EvalPlan` が typed に reject され、
   active generation へ暗黙に再配送されない。
5. read-only と dynamic removal の upstream/fixture 境界は Unsupported として evidence
   に記録し、Pass に転用しない。
6. `evidence/sv101/pc_c4_l1_typed_rejects.jsonl` に format ごとの machine-readable
   evidence、`evidence/sv101/pc-c4-l1-typed-rejects.md` に人間向け記録を残す。
