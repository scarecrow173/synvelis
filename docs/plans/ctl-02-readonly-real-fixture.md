---
id: "PLAN-BBSjlcyj3h4pzt1zrUc57h"
type: "plan"
status: "approved"
title: "CTL-02 readonly real fixture plan"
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
  implements:
    - "docs/specs/ctl-02-readonly-real-fixture.md"
    - "docs/designs/ctl-02-readonly-real-fixture.md"
  implemented-by:
    - "docs/tasks/ctl-02-readonly-real-fixture.md"
    - "docs/impl/ir/ctl-02-readonly-real-fixture.md"
  depends-on:
    - "docs/designs/ctl-02-readonly-real-fixture.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by: []
  verifies: []
  verified-by: []
  references:
    - "evidence/sv122/readonly-real-fixture-verification.md"
    - "evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-fixture-impact.md"
  defers: []
  deferred-by: []
---

# CTL-02 readonly real fixture plan

1. base SHA と ruviform resolved revision を確認する。
2. TIM-03 L1 shared helper に pinned `test_gain` の complete static catalog を追加する。
3. typed reject project fixture に readonly target を追加し、missing target を id 2 へ移す。
4. composition registration と manual bind を同じ 2-parameter catalog へ揃える。
5. readonly reject assertion を cause token、no staging、no session record、delivery isolation とセットにする。
6. catalog shape assert を追加し、dynamic removal boundary を evidence 上区別する。
7. canonical mise lane を実行し、JSONL evidence を抽出する。
8. lease 内 docs/evidence を更新し、docs index は更新しない。

## 検証計画

正規証拠は mise task とする。`fmt-check` が Windows `os error 206` で起動不能な場合は Pass にせず、package-scoped rustfmt check を補助証拠として区別する。`test-pc-c4-l1` は VST3/CLAP real ABI lane の canonical evidence とする。
