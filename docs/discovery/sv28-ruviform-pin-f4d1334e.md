---
id: "DISC-cEJPoJzYpOdLNcwvi0t9EEUo"
type: "discovery"
status: "resolved"
title: "SV#28 Ruviform pin f4d1334e 差分調査"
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
  depends-on: []
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from: []
  derived-by:
    - "docs/specs/sv28-ruviform-pin-f4d1334e.md"
    - "docs/designs/sv28-ruviform-pin-f4d1334e.md"
    - "docs/test-specs/sv28-ruviform-pin-f4d1334e.md"
  verifies: []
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

- before pin: `36867defc8db395768ddf397bfe746466dcb8542`（dispatch 時の Cargo.lock 実測、36 sources 単一 SHA）
- after pin: `f4d1334ef22af7b9781b27166c763512e8b1f44c`（2026-11-30 の `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` で freeze）
- synvelis base: `ba8d0984ff0d36d75fc289816c8944ae6d05a7e2`（dispatch 時の `origin/main` 実測。探索 snapshot から移動なし）
- open PR/branch collision: freeze 時に open PR なし、remote `chore/28-ruviform-pin-f4d1334e` なし
- candidate range: `36867def..f4d1334e` は線形 13 commits。`crates/` は 37 files / +6,152 / -416。全 tree は 150 files / +27,059 / -1,927 だが大半は upstream evidence/docs
- UI TS 差分 0 件、upstream root `Cargo.toml` / `Cargo.lock` 差分なし。`crates/` diff で公開 `pub` item の削除は確認されなかった

## 調査結果

target range の compile 面の中心は rf#1071 の host provenance query と wire v12、rf#1090 の `ParameterSnapshot` vocabulary である。`PluginFactory::adapter_load_provenance` は default implementation を持つ additive hook で、既存 implementor に新規実装を強制しない。wire v11→v12 は `QueryProvenance` と capability bit の追加だが、host/runner は同一 version を要求するため、test-only runner と fixture cdylib を同一 locked graph から build することが非回帰確認の条件になる。

runtime contract 面では rf#1089 の `ReadOnlyMeter` が consumer に見える fixture surface を変える。VST3/CLAP の `test_gain` は primary Gain に加えて read-only parameter を公開し、CLAP params count は 1 から 2 になる。Synvelis の既存 static catalog は Gain のみを前提にしたテスト表現を持つため、artifact-dependent lane の結果を pin 起因の fixture contract 変更と切り分けて記録する必要がある。

rf#1072 の expiry/echo-mismatch negative fixture、rf#1009 の xrun diagnostics、rf#1090 の re-enumeration contract docs は、consumer implementation を要求しない。negative evidence や diagnostics を positive acceptance、endpoint 実走、capture quality `Coordinated`、dynamic re-enumeration 対応へ転用しない。

詳細は `evidence/sv28/sv28-ruviform-pin-f4d1334e-diff-review.md` に記録した。
