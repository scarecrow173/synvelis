---
id: "DESIGN-sv28pin543dced7001"
type: "design"
status: "approved"
title: "SV#28 Ruviform pin 543dced7 適応設計"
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
  implements:
    - "docs/specs/sv28-ruviform-pin-543dced7.md"
  implemented-by: []
  depends-on:
    - "docs/specs/sv28-ruviform-pin-543dced7.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-543dced7.md"
    - "docs/specs/sv28-ruviform-pin-543dced7.md"
  derived-by:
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
- after pin: `543dced72218c93df510896a618024fe4eb80748`
- synvelis dispatch base: `3c41380399a3da45545922b1289a42bc4c9c6722`
- final integrated `origin/main`: `63f9cbaf078882c7d705339a3e479de6ddb96657`
- candidate range: 線形 5 commits。Rust crate source diff はなく、wire/fixture contract 変更も確認されていない
- post-target drift: freeze 時点ではなし。2026-12-05T16:17Z 再測定では upstream main が `3fcdc3ed2f6cc7a88cb4614ac769dac3044d4c3d` へ進んだ。`543dced7..3fcdc3ed` は docs/evidence 3 commits / 12 files / +2,892 / -151 で `crates/` diff 0、upstream `Cargo.lock` diff 0。fixed target は変更しない

## 設計

この slice は consumer 実装を追加せず、lockfile 上の ruviform revision だけを更新する。rf#1191 の driver/harness、rf#1195 の consumer-verify wiring、rf#1171 の ADR、legacy browser/showcase removal は upstream artifact として取り込まれるが、Synvelis の production control surface や製品 acceptance には接続しない。pin 追従と機能採用の責務を分けるためである。

rf#1191 は Rust crate semantic ではなく measurement surface の変更である。test-signed virtual driver は `Removable` と `SurpriseRemovalOK` を返し、harness は documented eject path を precheck として観測する。eject が veto されても remove/recreate fallback へ進み、capability bitmask、CONFIGRET、veto type/name を artifact に残す。`stimulus` は実際に適用された removal stimulus、`eject_precheck` は documented eject API invocation の結果であり、両者を混同しない。この区別を consumer evidence に記録するが、製品 verdict へ転用しない。

legacy `ui/browser-test` / `ui/showcase` removal は upstream 側の obsolete 基盤削除である。Synvelis が vendor する `ui/core`、`ui/components`、`ui/binding`、`ui/viz`、`ui/guitest` に diff はない。したがって Synvelis の UI implementation を変更せず、vendor revision と frontend manifest の整合だけを確認する。

wire protocol と fixture contract は range 内で変更されていないが、36 ruviform packages の rev bump により TIM-04/TIM-03/PC-C4 の host、runner、fixture cdylib が同一 revisionで再 build される。handshake mismatch や fixture build failure がないことは dedicated lane で確認する。skip/ignored/artifact absent を Pass にしない。

compile/test 破壊が観測された場合、upstream API/behavior 変更由来か既存問題かを切り分ける。adapter fix が必要に見えても、本 slice の編集 lease には crates 配下の source/test file が含まれないため、修正前に Coordinator へ escalate する。lease を勝手に広げない。
