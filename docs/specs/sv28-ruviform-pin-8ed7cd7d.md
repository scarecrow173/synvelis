---
id: "SPEC-sv28pin8ed7cd7d0001"
type: "spec"
status: "approved"
title: "SV#28 Ruviform pin 8ed7cd7d 追従仕様"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-8ed7cd7d.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-8ed7cd7d.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-8ed7cd7d.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-8ed7cd7d.md"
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
    - "docs/designs/sv28-ruviform-pin-8ed7cd7d.md"
  depends-on:
    - "docs/discovery/sv28-ruviform-pin-8ed7cd7d.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-8ed7cd7d.md"
  derived-by:
    - "docs/designs/sv28-ruviform-pin-8ed7cd7d.md"
    - "docs/test-specs/sv28-ruviform-pin-8ed7cd7d.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-8ed7cd7d.md"
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-diff-review.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-pin-lock.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-consumer-impact.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-validation-summary.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-rollback.md"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-canonical-validation.tsv"
    - "evidence/sv28/sv28-ruviform-pin-8ed7cd7d-tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `29ee79587b4c80327e7a6532722a7a519a976c52`
- after pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`（Cargo.lock の 36 ruviform sources が単一 SHA）
- synvelis base: `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`
- candidate range: 線形 29 commits、`crates/` は 10 files / +3,555 / -124
- post-target drift: upstream main は後続 `46d2d1a646c73548bc8d131032f49d00cabd91b7` へ進んだが、`crates/` source diff は 0 files。Coordinator 確認により fixed target `8ed7cd7d` のまま扱う

## 要件

1. `Cargo.toml` へ恒久 rev を書かず、scoped `cargo update` のみで 36 ruviform sources を target 単一 SHA へ更新する。無関係な crates.io drift や新規 dependency drift を入れない。
2. `ui/vendor/ruviform` と frontend dist manifest を target SHA で再生成し、lock/vendor/manifest の整合を fail-closed で確認する。generated artifact は commit しない。
3. consumer 側の新機能採用は行わない。ruviform-audio-test の新規 oracle を製品テストへ移植せず、fault trace/provenance を使う製品機能、state-capture quality 採用、virtual driver removal acceptance、rf#1186 の製品解釈反映も行わない。
4. adapter fix の要不要は upstream 評価や推測だけで決めない。pin 更新後の compile/lint/test lane で非回帰を確認し、破壊があれば失敗ログと最小修正候補を切り分けて Coordinator へ escalate する。
5. wire protocol/fixture contract の変更は range 内で確認されていないが、TIM-04 real ABI/L1、TIM-03 L1、PC-C4 L1 で runner/fixture/host が同一 locked graph から build・実走できることを確認する。skip/ignored/artifact absent を Pass にしない。
6. `lint-recording-real-input` で optional `real-device` feature の compile/lint 非回帰を確認する。この lane は実 device test や provisioned endpoint acceptance の代用ではない。
7. docs index は編集しない。

## 非目標

ruviform-audio-test oracle の製品採用、fault trace/provenance を使う製品機能、state-capture quality 採用、rf#1118 virtual driver removal lifecycle の consumer acceptance、rf#1186 Unsupported 再分類の製品解釈への反映、cross-consumer exact tuple、AudioLens pin、rf#281/#219/#294 への最終報告、provisioned endpoint/実 GUI/実 device/市販 plugin/Native Dock acceptance、macOS/Linux L1 ローカル実行、post-merge 3OS CI または consumer-verify の統合判定。
