---
id: "TSPEC-Nqc32T0DIMQ6DDwXyf5to31Z"
type: "test-spec"
status: "approved"
title: "SV#28 Ruviform pin f4d1334e 検証仕様"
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
  implemented-by: []
  depends-on:
    - "docs/specs/sv28-ruviform-pin-f4d1334e.md"
    - "docs/designs/sv28-ruviform-pin-f4d1334e.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv28-ruviform-pin-f4d1334e.md"
    - "docs/designs/sv28-ruviform-pin-f4d1334e.md"
  derived-by: []
  verifies:
    - "docs/specs/sv28-ruviform-pin-f4d1334e.md"
    - "docs/designs/sv28-ruviform-pin-f4d1334e.md"
  verified-by: []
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
- after pin: `f4d1334ef22af7b9781b27166c763512e8b1f44c`
- synvelis base: `ba8d0984ff0d36d75fc289816c8944ae6d05a7e2`
- candidate range: 線形 13 commits、`crates/` は 37 files / +6,152 / -416

## 検証マトリクス

| lane | 判定 |
| --- | --- |
| `mise run verify-full` | workspace-wide fmt/check/lint/test の非回帰。Windows 長パスの環境失敗と pin 起因の失敗を分ける |
| `mise run test-tim04-real-abi` | VST3/CLAP fixture cdylib を build し、wire v12 を含む in-process real ABI state contract を実走 |
| `mise run test-tim04-l1` | TIM-04 L1 runner と fixture cdylib を同一 locked graph から build し、out-of-process/wire propagation を実走 |
| `mise run test-tim03-l1` / `mise run test-pc-c4-l1` | real ABI binding、static catalog、typed reject、RT contract の既存非回帰。read-only fixture surface による失敗は pin 起因として分類 |
| workspace/UI/native canonical 21 lanes | Task Spec の表どおり。skip/ignored/env missing を Pass にしない |

## evidence

- `evidence/sv28/sv28-ruviform-pin-f4d1334e-diff-review.md`
- `evidence/sv28/sv28-ruviform-pin-f4d1334e-pin-lock.md`
- `evidence/sv28/sv28-ruviform-pin-f4d1334e-fixture-impact.md`
- `evidence/sv28/sv28-ruviform-pin-f4d1334e-validation-summary.md`
- `evidence/sv28/sv28-ruviform-pin-f4d1334e-rollback.md`
- `evidence/sv28/sv28-ruviform-pin-f4d1334e-canonical-validation.tsv`
- `evidence/sv28/sv28-ruviform-pin-f4d1334e-tim04-permission-state-matrix.md`
- TIM-04 JSONL を出力できる場合は `evidence/sv28/sv28-ruviform-pin-f4d1334e-tim04-real-abi/` と `evidence/sv28/sv28-ruviform-pin-f4d1334e-tim04-l1/`

artifact-dependent lane は dedicated mise task が fixture/runner を build して実行した場合だけ Pass とする。rf#1071/rf#1072/rf#1089/rf#1009/rf#1090 の seam は採用しないため、provenance Verified、capture quality `Coordinated`、readonly typed reject 製品化、xrun acceptance、dynamic re-enumeration をこの slice の Pass に混同しない。特に PC-C4 typed-reject lane は現行 static catalog に対する非回帰であり、rf#1089 で追加された `ReadOnlyMeter` を real fixture enumeration から authority 化した証拠ではない。
