---
id: "DISC-sv28pin8ed7cd7d0001"
type: "discovery"
status: "resolved"
title: "SV#28 Ruviform pin 8ed7cd7d 差分調査"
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
    - "docs/specs/sv28-ruviform-pin-8ed7cd7d.md"
    - "docs/designs/sv28-ruviform-pin-8ed7cd7d.md"
    - "docs/test-specs/sv28-ruviform-pin-8ed7cd7d.md"
  verifies: []
  verified-by: []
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

- before pin: `29ee79587b4c80327e7a6532722a7a519a976c52`（dispatch 時の Cargo.lock 実測、36 sources 単一 SHA）
- after pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`（2026-12-05 の `git ls-remote https://github.com/scarecrow173/ruviform.git refs/heads/main` で freeze。upstream main と一致し drift なし）
- synvelis base: `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`（dispatch 時の `origin/main` 実測。Coordinator 指定 base snapshot と一致）
- open PR/branch collision: freeze 時に open PR なし、remote `chore/28-ruviform-pin-8ed7cd7d` なし
- candidate range: `29ee7958..8ed7cd7d` は線形 29 commits。全 tree は 222 files / +49,028 / -480 だが大半は upstream evidence/docs/driver harness。`crates/` は 10 files / +3,555 / -124
- post-target drift: canonical lane 完了後に upstream main は `46d2d1a646c73548bc8d131032f49d00cabd91b7` へ進んだ。`8ed7cd7d..46d2d1a6` は rf#281 consumer-verify workflow/contract test/docs/evidence のみで `crates/` source diff は 0 files。Coordinator 確認により fixed target `8ed7cd7d` のまま PR 化し、次回 pin bump で `46d2d1a6` 以降を target にする
- upstream `ui/` TypeScript 差分 0 件。`crates/*/src/*.rs` で削除された公開 `pub` item は確認されなかった

## 調査結果

target range の中心は rf#1118 系 virtual audio driver/removal lifecycle harness、ruviform-audio-device の Windows `real-device` feature 配下の fault trace/provenance、ruviform-audio-test の additive PCM oracle、ruviform-io-wav の test-only oracle 接続、rf#1186 positive xrun injection の正式 Unsupported 再分類である。

`ruviform-audio-device/src/error.rs` は cpal error mapping の分岐を変えず、Windows + `real-device` feature + `RUVIFORM_FAULT_DEVICE_LOSS_TRACE=1` のときだけ内部 trace を出す。`wasapi_input.rs` は同じ opt-in 条件で WASAPI capture の `GetNextPacketSize`/`GetBuffer`/`ReleaseBuffer` 観測を bounded buffer に記録する。production semantic の恒常変更とは評価しないが、Synvelis の optional production dependencyなので compile/lint 非回帰は `lint-recording-real-input` で確認する。

`ruviform-audio-test` の新規 oracle は additive であり、consumer への移植はこの slice の scope ではない。`ruviform-io-wav` は production source を変更せず、round-trip test だけが独立 oracle を使う。wire protocol と TIM-03/TIM-04/PC-C4 fixture contract の変更は range 内で確認されなかったが、36 package の rev bump で host/runner/fixture graph が再 build されるため、dedicated lane で実走非回帰を確認する。

rf#1118 virtual driver/harness evidence と rf#1186 Unsupported 再分類は upstream classification として記録する。Synvelis の endpoint acceptance、regression count zero、state-capture quality、real-device acceptance の証拠へ転用しない。

詳細は `evidence/sv28/sv28-ruviform-pin-8ed7cd7d-diff-review.md` に記録した。
