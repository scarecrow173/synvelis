---
id: "DESIGN-pUP3YcQ2Ei9zrJe8eJcATMdv"
type: "design"
status: "approved"
title: "SV#28 Ruviform pin f4d1334e 適応設計"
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
  implements:
    - "docs/specs/sv28-ruviform-pin-f4d1334e.md"
  implemented-by: []
  depends-on:
    - "docs/specs/sv28-ruviform-pin-f4d1334e.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-f4d1334e.md"
    - "docs/specs/sv28-ruviform-pin-f4d1334e.md"
  derived-by:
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
- after pin: `f4d1334ef22af7b9781b27166c763512e8b1f44c`
- synvelis base: `ba8d0984ff0d36d75fc289816c8944ae6d05a7e2`
- candidate range: 線形 13 commits。wire/fixture contract と additive vocabulary を含む

## 設計

この slice は consumer 実装を追加せず、lockfile 上の ruviform revision だけを更新する。provenance API、`ParameterSnapshot`、capture agreement、xrun diagnostics は upstream vocabulary/evidence として取り込まれるが、Synvelis の production control surface には接続しない。これは機能を拒否するのではなく、pin 追従と機能採用の責務を分けるためである。

wire v12 では `QueryProvenance` が追加され、host/runner が同一 protocol version を要求する。Synvelis は `QueryProvenance` を呼ばないが、TIM-04 の test-only runner と fixture cdylib は同じ Cargo.lock revision から build されるため、revision を揃えたままなら handshake は wire v12 で成立する。確認すべき境界は provenance の意味論ではなく、dedicated lane が artifact を実際に build し、protocol mismatch や fixture build failure なく state/capture contract を実行できるかである。

rf#1089 の read-only fixture は、既存 catalog を製品仕様へ拡張する根拠にしない。Synvelis の static catalog は現行の責務では Gain のみを登録する設計であり、`ReadOnlyMeter` を検出したからといって authority/typed reject をこの slice で実装しない。既存 PC-C4 typed-reject evidence には rf#1089 前の「test_gain に read-only parameter がない」という記録と、id 1 を missing parameter に使う表現が残る。pin 後は id 1 が `ReadOnlyMeter` であるため、lane が pass しても real fixture enumeration に基づく readonly typed reject の成立証拠には読み替えない。失敗が出た場合は upstream fixture surface の変更として分類し、catalog authority / readonly typed reject evidence は sv#101/#122 の owner へ残す。

rf#1072 の negative fixture は agreement token/capability の不成立を示す upstream evidence であり、Synvelis の byte-only `SaveState`/`RestoreState` quality を `Coordinated` へ昇格する材料ではない。rf#1009 diagnostics も provisioned endpoint や xrun regression acceptance の証拠ではない。rf#1090 の `ParameterSnapshot` は vocabulary 追加であり、dynamic post-attach re-enumeration の consumer implementation を意味しない。
