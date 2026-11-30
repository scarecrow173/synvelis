---
id: "TSPEC-gwaajp1Ng8k9Hy2WYWxlk3"
type: "test-spec"
status: "approved"
title: "CTL-02 readonly real fixture test spec"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/specs/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/designs/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/plans/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/test-specs/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/tasks/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "docs/impl/ir/ctl-02-readonly-real-fixture.md"
      - type: "file"
        path: "evidence/sv122/readonly-real-fixture-verification.md"
      - type: "file"
        path: "evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl"
    modified:
      - type: "file"
        path: "crates/synvelis-app/tests/pc_c4_l1_typed_rejects.rs"
      - type: "file"
        path: "crates/synvelis-app/tests/common/tim03_l1.rs"
    deleted: []
    renamed: []
    moved: []
    generated: []
  implements: []
  implemented-by:
    - "docs/impl/ir/ctl-02-readonly-real-fixture.md"
  depends-on:
    - "docs/specs/ctl-02-readonly-real-fixture.md"
    - "docs/designs/ctl-02-readonly-real-fixture.md"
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
    - "docs/specs/ctl-02-readonly-real-fixture.md"
  verified-by: []
  references:
    - "evidence/sv122/readonly-real-fixture-verification.md"
    - "evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-fixture-impact.md"
  defers: []
  deferred-by: []
---

# CTL-02 readonly real fixture test spec

## Cases

- `pc_c4_l1_vst3_typed_rejects`
- `pc_c4_l1_clap_typed_rejects`

正規実行は `mise run test-pc-c4-l1`。machine-readable evidence は `evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl` とする。

## Inputs

- ruviform resolved revision `f4d1334ef22af7b9781b27166c763512e8b1f44c`。
- static catalog: `Gain` id 0 `AUTOMATABLE` [0,2]/1.0、`ReadOnlyMeter` id 1 `READONLY` [0,1]/1.0。
- readonly target: `ReadOnlyMeter` id 1 に対応する `ProcessorParam` target。
- missing target: catalog に存在しない id 2。
- writable positive control: target A normalized 0.25、target B normalized 0.375。

## Expectations / fail conditions

Pass 条件: catalog shape assert が fixture surface と missing id 2 の不在を確認し、readonly bind が `BindingError::WriteRejected` / `param_readonly` で失敗し、plan generation・session binding record・wrong-target delivery がなく、positive control A/B が correct target ledger と PCM oracleで観測され、generation/instance pin と rebind oracle が Pass になること。dynamic post-attach removal は Unsupported boundary として明示する。

Fail 条件: readonly case を Unsupported のまま残す、fake-only oracle を real fixture Pass に転用する、id 1 を missing とみなす、reject で staging/binding record が残る、wrong-target delivery が 0 でない、片方の ABI 結果を両 ABI Pass と記録する。
