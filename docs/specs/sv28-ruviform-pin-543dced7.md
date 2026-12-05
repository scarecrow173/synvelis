---
id: "SPEC-sv28pin543dced70001"
type: "spec"
status: "approved"
title: "SV#28 Ruviform pin 543dced7 追従仕様"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-543dced7.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-543dced7.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-543dced7.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-543dced7.md"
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
    - "docs/designs/sv28-ruviform-pin-543dced7.md"
  depends-on:
    - "docs/discovery/sv28-ruviform-pin-543dced7.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-543dced7.md"
  derived-by:
    - "docs/designs/sv28-ruviform-pin-543dced7.md"
    - "docs/test-specs/sv28-ruviform-pin-543dced7.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-543dced7.md"
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-diff-review.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-pin-lock.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-consumer-impact.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-validation-summary.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-rollback.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-canonical-validation.tsv"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-short-path.md"
    - "evidence/sv28/sv28-ruviform-pin-543dced7-tim04-permission-state-matrix.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- after pin: `543dced72218c93df510896a618024fe4eb80748`（Cargo.lock の 36 ruviform sources が単一 SHA）
- synvelis dispatch base: `3c41380399a3da45545922b1289a42bc4c9c6722`
- final integrated `origin/main`: `63f9cbaf078882c7d705339a3e479de6ddb96657`
- candidate range: 線形 5 commits / 82 files / +1,086 / -7,841。`crates/` source diff 0 files、upstream `Cargo.lock` diff 0 files
- post-target drift: freeze 時点ではなし。2026-12-05T16:17Z 再測定では upstream main が `3fcdc3ed2f6cc7a88cb4614ac769dac3044d4c3d` へ進んだ。`543dced7..3fcdc3ed` は docs/evidence 3 commits / 12 files / +2,892 / -151 で `crates/` diff 0、upstream `Cargo.lock` diff 0。fixed target は変更しない

## 要件

1. `Cargo.toml` へ恒久 rev を書かず、scoped `cargo update` のみで 36 ruviform sources を target 単一 SHA へ更新する。無関係な crates.io drift や新規 dependency drift を入れない。
2. `ui/vendor/ruviform` と frontend dist manifest を target SHA で再生成し、lock/vendor/manifest の整合を fail-closed で確認する。generated artifact は commit しない。
3. consumer 側の新機能採用は行わない。rf#1191 harness の製品解釈への反映、virtual endpoint acceptance の完了扱い、sv#115 post-rf1191 provisioned rerun、consumer-verify exact run、cron-independent cross-consumer tuple の提出は行わない。
4. rf#1191 driver/harness 変更は pinned checkout から provision される measurement surface として分類する。`Removable` / `SurpriseRemovalOK` capability、eject precheck、capability/veto artifact capture、eject veto 後の remove/recreate fallback、`stimulus` と `eject_precheck` の分離を evidence に記録する。
5. adapter fix の要不要は upstream 評価や推測だけで決めない。pin 更新後の compile/lint/test lane で非回帰を確認し、破壊があれば失敗ログと最小修正候補を切り分けて Coordinator へ escalate する。
6. wire protocol/fixture contract の変更は range 内で確認されていないが、TIM-04 real ABI/L1、TIM-03 L1、PC-C4 L1 で runner/fixture/host が同一 locked graph から build・実走できることを確認する。skip/ignored/artifact absent を Pass にしない。
7. `lint-recording-real-input` で optional `real-device` feature の compile/lint 非回帰を確認する。この lane は実 device test や provisioned endpoint acceptance の代用ではない。
8. docs index は編集しない。

## 非目標

rf#1191 harness の製品解釈への反映、virtual endpoint acceptance、device-loss recovery 完了、open-stream typed invalidation、manual reopen capability の Synvelis verdict、sv#115 post-rf1191 provisioned rerun、cross-consumer exact tuple、AudioLens pin、rf#281/#219/#294 への最終報告、provisioned endpoint/実 GUI/実 device/市販 plugin/Native Dock acceptance、macOS/Linux L1 ローカル実行、post-merge 3OS CI または consumer-verify の統合判定。
