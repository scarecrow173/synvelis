---
id: "DISC-sv28pin543dced70001"
type: "discovery"
status: "resolved"
title: "SV#28 Ruviform pin 543dced7 差分調査"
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
    - "docs/specs/sv28-ruviform-pin-543dced7.md"
    - "docs/designs/sv28-ruviform-pin-543dced7.md"
    - "docs/test-specs/sv28-ruviform-pin-543dced7.md"
  verifies: []
  verified-by: []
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

- before pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`（dispatch 時の Cargo.lock 実測、36 sources 単一 SHA）
- after pin: `543dced72218c93df510896a618024fe4eb80748`（2026-12-05 の `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` で freeze。upstream main と一致し drift なし）
- synvelis dispatch base: `3c41380399a3da45545922b1289a42bc4c9c6722`（dispatch 時の `origin/main` 実測。Coordinator 指定 base snapshot と一致）
- final integrated `origin/main`: `63f9cbaf078882c7d705339a3e479de6ddb96657`（canonical lane 再実行前に fast-forward 取込み）
- open PR/branch collision: freeze 時に open PR なし、remote `chore/28-ruviform-pin-543dced7` なし
- candidate range: `8ed7cd7d..543dced7` は線形 5 commits / 82 files / +1,086 / -7,841。merge commit 0
- `crates/` source diff: 0 files。upstream `Cargo.lock` diff: 0 files。Synvelis vendor 対象 `ui/core` / `ui/components` / `ui/binding` / `ui/viz` / `ui/guitest` diff: 各 0 files
- post-target drift: freeze 時点ではなし。2026-12-05T16:17Z 再測定では upstream main が `3fcdc3ed2f6cc7a88cb4614ac769dac3044d4c3d` へ進んだ。`543dced7..3fcdc3ed` は docs/evidence 3 commits / 12 files / +2,892 / -151 で `crates/` diff 0、upstream `Cargo.lock` diff 0。fixed target は変更しない

## 調査結果

target range は Rust crate source を変更しない。したがって public API、behavior、feature、dependency の crate diff はなく、upstream lockfile 起因の transitive dependency drift もない。consumer lockfile に入る変更は 36 ruviform package の source SHA 置換だけである。

それでもこの bump は no-op ではない。consumer の virtual endpoint workflow は pinned ruviform checkout から driver/harness を provision する。rf#1191 は test-signed virtual driver の capability、documented eject precheck、capability/veto artifact capture、eject veto 後の remove/recreate fallback、actual stimulus と eject precheck の分離を変更した。この measurement surface が consumer EXT-L3 evidence に乗ることが本 slice の意味である。

rf#1195 consumer-verify wiring、rf#1171 ADR、legacy `ui/browser-test` / `ui/showcase` removal は upstream の workflow/docs/legacy UI 基盤整理である。Synvelis vendor 対象 5 package に diff はなく、legacy removal は Synvelis の UI 機能退行とはみなさない。consumer-verify や OBS wiring の upstream evidence を Synvelis Pass へ転用しない。

wire protocol、TIM-03/TIM-04/PC-C4 fixture contract、`crates/ruviform-plugin-*` source diff は range 内で確認されなかった。ただし 36 package の rev bump により host/runner/fixture graph が再 build されるため、dedicated lane で build と実走非回帰を確認する。詳細は `evidence/sv28/sv28-ruviform-pin-543dced7-diff-review.md` に記録した。
