---
id: "DISC-JaYgcGdxDf8wPjmsm7NvCz"
type: "discovery"
status: "resolved"
title: "SV#28 Ruviform pin 36867def 差分調査"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added:
      - type: "file"
        path: "docs/discovery/sv28-ruviform-pin-36867def.md"
      - type: "file"
        path: "docs/specs/sv28-ruviform-pin-36867def.md"
      - type: "file"
        path: "docs/designs/sv28-ruviform-pin-36867def.md"
      - type: "file"
        path: "docs/test-specs/sv28-ruviform-pin-36867def.md"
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
    - "docs/specs/sv28-ruviform-pin-36867def.md"
    - "docs/designs/sv28-ruviform-pin-36867def.md"
    - "docs/test-specs/sv28-ruviform-pin-36867def.md"
  verifies: []
  verified-by: []
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/ruviform-36867def-diff-review.md"
    - "evidence/sv28/pin-lock-evidence-36867def.md"
    - "evidence/sv28/tim04-permission-state-matrix-36867def.md"
  defers: []
  deferred-by: []
---

## 固定条件

- before pin: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`（dispatch 時の Cargo.lock 実測、36 sources 単一 SHA）
- after pin: `36867defc8db395768ddf397bfe746466dcb8542`（2026-11-30T04:00Z 前後の `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` で freeze）
- synvelis base: `3cf745e0605e8cd25826f28a04dad51f75cf37b0`（dispatch 時 `origin/main` 実測。Spec 起稿時点の `5f8e6a271870344f186e9b0de958c035f6a8b3eb` から進行）
- open PR/branch collision: freeze 時に open PR なし、remote `chore/28-ruviform-pin-36867def-new` なし
- candidate range: `ef848f5c..36867def` は 16 commits。`crates/` は 21 files / +7,789 / -113。全 tree は 179 files / +108,666 / -274 だが大半は upstream evidence/docs
- UI TS 差分 0 件、upstream root `Cargo.toml` 差分なし、fixture crate `Cargo.toml` 2 件のみ。`crates/` diff で削除された公開 `pub` item は走査で確認されなかった

## 調査結果

Spec 起稿時点の 41 commits 評価は今回の before pin に対して stale だった。rf#1070 の `HostError::PermissionDenied`、wire v10、`test_fault` state permission surface は before pin `ef848f5c` に既に含まれ、`ef848f5c..36867def` では `ruviform-plugin-core` と VST3/CLAP `fault` fixture に差分がない。したがって本 slice の rf#1070 対応は、前回 slice で main へ入った Synvelis adapter/TIM-04 oracle の再検証であり、同じ適応を重複実装しない。

target range の中心は rf#1071/rf#1072 foundation の後続統合である。rf#1071 側は real ABI offline render verification harness、offline crash/timeout outcome matrix、capture provenance integration を追加する。rf#1072 側は production runner の agreement pass-through と VST3/CLAP `test_stateful` の fixture-private coordinated capture seam を追加する。`SaveState`/`RestoreState` の byte-only contract を除去する変更ではなく、Synvelis は agreement token/capability を採用しない。

rf#1009 observability/docs、rf#281 consumer oracle lane wiring、consumer-verify exact tuple evidenceも含まれるが、Synvelis の compile/runtime contract を直接変えるものではない。upstream capability matrix の scoped `Verified` は fixture-private evidence の記録であり、Synvelis の offline render/coordinated capture acceptance へ転用しない。

詳細は `evidence/sv28/ruviform-36867def-diff-review.md` に記録する。
