---
id: "TSPEC-pcC4L1TypedReject01"
type: "test-spec"
status: "approved"
title: "PC-C4 L1 typed reject matrix test spec"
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
    - "docs/impl/ir/pc-c4-l1-typed-rejects.md"
  depends-on:
    - "docs/specs/pc-c4-l1-typed-rejects.md"
    - "docs/designs/pc-c4-l1-typed-rejects.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/pc-c4-l1-real-abi-binding.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies:
    - "docs/specs/pc-c4-l1-typed-rejects.md"
  verified-by: []
  references:
    - "evidence/sv101/pc_c4_l1_typed_rejects.jsonl"
  defers: []
  deferred-by: []
---

# PC-C4 L1 typed reject matrix test spec

## Cases

- `pc_c4_l1_vst3_typed_rejects`
- `pc_c4_l1_clap_typed_rejects`

正規実行は `mise run test-pc-c4-l1`。lane は runner build、既存
`pc_c4_l1_real_abi_binding`、新規 `pc_c4_l1_typed_rejects` をこの順に実行する。
artifact 不在は skip ではなく fail-closed。

## Inputs

- 48kHz、stereo、256 frames/block、L=0.25/R=-0.25 fixed clip。
- 3 つの real `test_gain` instance。A は audible/positive target、B は independent
  control target、第 3 instance は frame-base mismatch constructor の sacrificial target。
- correct write: A normalized 0.25（plain gain 0.5）、B normalized 0.375（plain gain 0.75）。
- rejected probe value: normalized 0.66（misdelivery 時は plain gain 1.32）。
- queue probe value: normalized 0.15（misdelivery 時は plain gain 0.3）。

## Expectations / fail conditions

Pass 条件:

1. automatic attach が初期 depth-source cycle で typed `ControlCycle` failure となり、
   production one-shot controls を public seam から取得できる。
2. frame-base mismatch、foreign instance、instance/capability/graph pin drift、defunct
   record、param mismatch、static catalog absence、unsupported means、queue full、stale
   plan、rebind old record が期待どおり typed reject になる。
3. reject-only phase の後で両 node の `last_plan_generation` が `None`（atomic に staging
   されていない）。
4. correct A/B write がそれぞれの ledger で `Dispatched` projection を持ち、reject value
   と cross-target value が両 ledgerで 0 件。
5. PCM が unity gain を先に、half gain を後に観測し、reject gain 1.32 相当が 0 sample。
6. rebind で instance/generation が更新され、旧 record が `InstanceMismatch`。
7. read-only は Unsupported、dynamic removal boundary が evidence 上区別される。

Fail 条件: 上記不一致、fake/in-process route、missing artifact、 reject 語彙の欠落、
wrong-target/cross-target observation、Unsupported の Pass 転用、PCM だけで frame
precision を主張すること。
