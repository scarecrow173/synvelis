---
id: "TASK-O5kpaObGa2wCRPVh0KXY9U"
type: "task"
status: "done"
title: "CTL-02 readonly real fixture tasks"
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
    - "docs/plans/ctl-02-readonly-real-fixture.md"
  implemented-by:
    - "docs/impl/ir/ctl-02-readonly-real-fixture.md"
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related:
    - "docs/test-specs/ctl-02-readonly-real-fixture.md"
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

# CTL-02 readonly real fixture tasks

## 完了

- [x] base `e4296c688270daf0e0189c671bd1c1931618cbf6` と ruviform pin `f4d1334ef22af7b9781b27166c763512e8b1f44c` を確認。
- [x] `readonly_meter_param()` / `test_gain_params()` を TIM-03 L1 helper へ追加。
- [x] PC-C4 L1 typed reject catalog を `Gain` + `ReadOnlyMeter` の 2 件へ更新。
- [x] readonly target を project fixture へ追加し、missing target を id 2 へ修正。
- [x] readonly real fixture reject assertion、no staging/no binding record、wrong-target isolation、catalog shape assert を実装。
- [x] VST3/CLAP canonical lane `mise run test-pc-c4-l1` を実行。
- [x] evidence JSONL/MD と lease 内 docs を作成。

## 完了処理

- [x] canonical verification lane を記録。
- [x] commit、push、PR 作成。
- [ ] docs index 整備（Coordinator 統合時）。

## 後続 slice / gate

- [ ] dynamic post-attach parameter removal/re-enumeration（rf#1090 側の未完了領域）。
- [ ] output Reported fixture、offline parity、Realtime/Offline/2Window。
- [ ] GUI、AudioLens、cross-oracle、3OS/CI、Issue #122 全体の最終受入。
