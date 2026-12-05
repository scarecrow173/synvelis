---
id: "DESIGN-sv28pin8ed7cd7d001"
type: "design"
status: "approved"
title: "SV#28 Ruviform pin 8ed7cd7d 適応設計"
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
  implements:
    - "docs/specs/sv28-ruviform-pin-8ed7cd7d.md"
  implemented-by: []
  depends-on:
    - "docs/specs/sv28-ruviform-pin-8ed7cd7d.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-8ed7cd7d.md"
    - "docs/specs/sv28-ruviform-pin-8ed7cd7d.md"
  derived-by:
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
- after pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- synvelis base: `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`
- candidate range: 線形 29 commits。upstream test harness/evidence/additive oracle が中心で、wire/fixture contract 変更は確認されていない
- post-target drift: upstream main は後続 `46d2d1a646c73548bc8d131032f49d00cabd91b7` へ進んだが、`crates/` source diff は 0 files。Coordinator 確認により fixed target `8ed7cd7d` のまま扱う

## 設計

この slice は consumer 実装を追加せず、lockfile 上の ruviform revision だけを更新する。ruviform-audio-test の新規 oracle、ruviform-audio-device の fault trace/provenance、rf#1118 virtual driver harness、rf#1186 Unsupported 再分類は upstream vocabulary/evidence として取り込まれるが、Synvelis の production control surface や製品 acceptance には接続しない。pin 追従と機能採用の責務を分けるためである。

`ruviform-audio-device` の変更は Windows `real-device` feature 配下に限られる。`error.rs` の error mapping 分岐は変わらず、`RUVIFORM_FAULT_DEVICE_LOSS_TRACE=1` のときだけ内部診断が有効になる。`wasapi_input.rs` は同じ opt-in 条件で capture API call provenance を記録する。Synvelis はこの機能を有効化する製品コードを追加しない。確認すべき境界は fault trace の意味論ではなく、`synvelis-recording` の optional production dependency が feature 有効で compile/lint に通るかである。

`ruviform-audio-test` の変更は additive oracle と witness の追加である。既存公開 API の削除がないことを diff で確認したが、これだけを根拠に consumer 非回帰とみなさない。dev dependency を通る既存テストが compile・実行できることを workspace lane で確認する。新しい oracle の製品テスト移植は後続 Issue の責務とする。

`ruviform-io-wav` の production source は変更されていない。upstream の変更は round-trip test から独立 PCM oracle を参照する test-only 接続と、その dev-dependency 追加である。したがって Synvelis production WAV export/playback の contract が upstream diff で変わったとはみなさない。既存 headless/export lane の非回帰をもって consumer 影響なしを確認する。

wire protocol と fixture contract は range 内で変更されていないが、36 ruviform packages の rev bump により TIM-04/TIM-03/PC-C4 の host、runner、fixture cdylib が同一 revisionで再 build される。handshake mismatch や fixture build failure がないことは dedicated lane で確認する。skip/ignored/artifact absent を Pass にしない。

compile/test 破壊が観測された場合、upstream API/behavior 変更由来か既存問題かを切り分ける。adapter fix が必要に見えても、本 slice の編集 lease には crates 配下の source/test file が含まれないため、修正前に Coordinator へ escalate する。lease を勝手に広げない。
