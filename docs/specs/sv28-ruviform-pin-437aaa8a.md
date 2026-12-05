---
id: "SPEC-sv28pin437aaa8a001"
type: "spec"
status: "approved"
title: "SV#28 Ruviform pin 437aaa8a 追従仕様"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-437aaa8a.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-437aaa8a.md"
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
    - "docs/designs/sv28-ruviform-pin-437aaa8a.md"
  depends-on:
    - "docs/discovery/sv28-ruviform-pin-437aaa8a.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-437aaa8a.md"
  derived-by:
    - "docs/designs/sv28-ruviform-pin-437aaa8a.md"
    - "docs/test-specs/sv28-ruviform-pin-437aaa8a.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-437aaa8a.md"
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-diff-review.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-pin-lock.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-consumer-impact.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-validation-summary.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-rollback.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-canonical-validation.tsv"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-short-path.md"
    - "evidence/sv28/sv28-ruviform-pin-437aaa8a-tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `543dced72218c93df510896a618024fe4eb80748`（dispatch 時の Cargo.lock 実測、36 sources 単一 SHA）
- after pin / fixed target: `437aaa8ab81a23c92915573dcd56c50fbb817899`（2026-12-05T20:07Z の `git ls-remote` で upstream main と一致。freeze 時点の post-target drift なし）
- synvelis dispatch base: `76656f134f83e358da5c645fb9c4bac856392c62`（実作業前に fetch し、HEAD と一致）
- final integrated `origin/main`: `6dd97f39bf36e8229d048383cd259389568aa763`（canonical lane 実施前に fast-forward 取込み。 upstream diff は TIM-04 save-path wiring PR #883/#886 で、Cargo.lock diff 0）
- candidate range: `543dced7..437aaa8a` は線形 5 commits / 27 files / +6,226 / -190、merge commit 0
- `crates/` source diff: 7 files / +2,670 / -39。rf#1200 implementation `5d894eaf8d42f059deb4c5604a25608629770a1c` が本体
- upstream `Cargo.lock` diff: 0 files。Cargo.toml / feature diff: 0 files。vendor 対象 `ui/core` / `ui/components` / `ui/binding` / `ui/viz` / `ui/guitest` diff: 各 0 files
- `5d894eaf..437aaa8a`: upstream docs index 3 files / +6 のみ。target を implementation commit ではなく current main `437aaa8a` に固定する根拠は、この差分が semantic を持たない upstream index 更新だけであること

## 要件

1. `Cargo.toml` へ恒久 rev を書かず、scoped `cargo update` のみで 36 ruviform sources を target 単一 SHA へ更新する。無関係な crates.io drift や新規 dependency drift を入れない。
2. `ui/vendor/ruviform` と frontend dist manifest を target SHA で再生成し、lock/vendor/manifest の整合を fail-closed で確認する。generated artifact は commit しない。
3. 本 bump を feature-bearing として扱う。rf#1200 scheduled-control contract API を locked graph で利用可能にし、sv#127 TIM-03 consumer implementation S1 を unblock するが、本 slice で新 API consumer adoption は行わない。
4. crates diff が non-zero であることを隠さない。additive public API、既存 API 互換性、receipt path/drain order、legacy scheduler behavior の保持を diff review と既存 lane で分類する。
5. adapter fix の要不要は upstream 評価や推測だけで決めない。pin 更新後の compile/lint/test lane で非回帰を確認し、破壊があれば失敗ログと最小修正候補を切り分けて Coordinator へ escalate する。
6. rf#1200 は bridge/node/receipt path に触れるため、TIM-04 real ABI/L1、TIM-03 L1、PC-C4 L1 で runner/fixture/host が同一 locked graph から build・実走できること、既存 receipt/ordering oracle が変わらないことを確認する。skip/ignored/artifact absent を Pass にしない。
7. `lint-recording-real-input` で optional `real-device` feature の compile/lint 非回帰を確認する。この lane は実 device test や provisioned endpoint acceptance の代用ではない。
8. docs index は編集しない。

## 非目標

sv#127 TIM-03 arbitrary interior scheduling consumer implementation S1/S2/S3、rf#1200 upstream acceptance の完了扱い、upstream covering evidence の Synvelis consumer Pass への転用、cross-consumer exact tuple 提出、AudioLens pin 更新、rf#281/#219/#294 への最終報告、provisioned endpoint/実 GUI/実 device/市販 plugin/Native Dock acceptance、macOS/Linux L1 ローカル実行、post-merge 3OS CI または consumer-verify の統合判定、adapter/source 変更。
