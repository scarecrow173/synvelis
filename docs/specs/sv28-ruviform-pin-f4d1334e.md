---
id: "SPEC-ztAMwo70E7kuLC4dT0k5HVad"
type: "spec"
status: "approved"
title: "SV#28 Ruviform pin f4d1334e 追従仕様"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-f4d1334e.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-f4d1334e.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-f4d1334e.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-f4d1334e.md"
      - type: "file"
        path: "evidence/sv28/"
    modified:
      - type: "file"
        path: "Cargo.lock"
    deleted: []
    renamed: []
    moved: []
    generated:
      - type: "file"
        path: "ui/vendor/ruviform"
      - type: "file"
        path: "crates/synvelis-app/frontend/dist"
  implements: []
  implemented-by:
    - "docs/designs/sv28-ruviform-pin-f4d1334e.md"
  depends-on:
    - "docs/discovery/sv28-ruviform-pin-f4d1334e.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-f4d1334e.md"
  derived-by:
    - "docs/designs/sv28-ruviform-pin-f4d1334e.md"
    - "docs/test-specs/sv28-ruviform-pin-f4d1334e.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-f4d1334e.md"
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-diff-review.md"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-pin-lock.md"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-fixture-impact.md"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-validation-summary.md"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-canonical-validation.tsv"
    - "evidence/sv28/sv28-ruviform-pin-f4d1334e-tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `36867defc8db395768ddf397bfe746466dcb8542`
- after pin: `f4d1334ef22af7b9781b27166c763512e8b1f44c`（Cargo.lock の 36 ruviform sources が単一 SHA）
- synvelis base: `ba8d0984ff0d36d75fc289816c8944ae6d05a7e2`
- candidate range: 線形 13 commits、`crates/` は 37 files / +6,152 / -416

## 要件

1. `Cargo.toml` へ恒久 rev を書かず、scoped `cargo update` のみで 36 ruviform sources を target 単一 SHA へ更新する。無関係な crates.io drift を入れない。
2. `ui/vendor/ruviform` と frontend dist manifest を target SHA で再生成し、lock/vendor/manifest の整合を fail-closed で確認する。generated artifact は commit しない。
3. wire v12 を採用機能として consumer へ接続せず、runner/fixture/host が同一 locked graph では protocol mismatch とならないことを TIM-04 dedicated lane で確認する。
4. `ReadOnlyMeter` 追加による VST3/CLAP `test_gain` parameter surface 変更を fixture contract 変更として分類し、TIM-03/TIM-04/PC-C4 lane の結果を target SHA で記録する。PC-C4 lane が pass しても、static catalog に基づく既存 evidence を real fixture enumeration に基づく readonly typed reject の成立証拠へ読み替えない。readonly typed reject の製品化は sv#101/#122 に残す。
5. rf#1071 provenance/offline attestation、rf#1072 coordinated capture、rf#1009 xrun diagnostics、rf#1090 dynamic re-enumeration は consumer 実装へ採用しない。upstream negative evidence を positive acceptance へ転用しない。
6. docs index は編集しない。

## 非目標

`QueryProvenance` や provenance projection の consumer 採用、offline render `Verified` harness 実装、coordinated capture agreement token/capability、readonly typed reject の製品実装、dynamic re-enumeration 実装、cross-consumer tuple、AudioLens pin、sv#128 blockedBy 解除、provisioned endpoint/実 GUI/実 device/市販 plugin acceptance。
