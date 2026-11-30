---
id: "DISC-T8YfyYF8cvFQRnYdctcjhV"
type: "discovery"
status: "resolved"
title: "CTL-02 readonly real fixture discovery"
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
  implemented-by: []
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/specs/pc-c4-l1-typed-rejects.md"
  refines: []
  refined-by: []
  derives-from: []
  derived-by:
    - "docs/specs/ctl-02-readonly-real-fixture.md"
    - "docs/designs/ctl-02-readonly-real-fixture.md"
    - "docs/test-specs/ctl-02-readonly-real-fixture.md"
  verifies: []
  verified-by: []
  references:
    - "evidence/sv122/readonly-real-fixture-verification.md"
    - "evidence/sv122/pc_c4_l1_typed_rejects_readonly.jsonl"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-fixture-impact.md"
  defers: []
  deferred-by: []
---

# CTL-02 readonly real fixture discovery

## 固定条件

- synvelis base: `e4296c688270daf0e0189c671bd1c1931618cbf6`
- ruviform resolved revision: `f4d1334ef22af7b9781b27166c763512e8b1f44c`
- fixture surface: `Gain` id 0 `AUTOMATABLE` [0,2]/1.0、`ReadOnlyMeter` id 1 `READONLY` [0,1]/1.0

## 調査結果

sv#28 の pin 差分調査で、rf#1089 により VST3/CLAP `test_gain` が read-only parameter を公開するようになった。sv#101 当時の PC-C4 L1 typed reject matrix は read-only parameter を持たない fixture を前提に readonly reject を Unsupported とし、missing-param case に id 1 を使っていた。pinned revision では id 1 が実在するため、そのままでは catalog 契約を偽る。

L1 composition seam は host parameter enumeration を公開せず、production composition は explicit static catalog を authority として登録する。したがって test harness は enumeration を捏造せず、pinned fixture surface を正直に表現した 2-parameter catalog を渡す必要がある。

## 結論

readonly typed reject は real fixture で検証可能になった。`ReadOnlyMeter` を static catalog に登録し、対応する `ProcessorParam` target を project fixture へ追加すれば、production `session.bind` が `BindingError::WriteRejected` の upstream token `param_readonly` を返すことを VST3/CLAP で実測できる。dynamic post-attach parameter removal/re-enumeration は pinned host に real re-enumeration API がなく Unsupported 境界として残る。
