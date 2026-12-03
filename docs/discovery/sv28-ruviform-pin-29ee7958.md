---
id: "DISC-SPGkFWFHL5JLuLqSq6A7Vt4R6"
type: "discovery"
status: "resolved"
title: "SV#28 Ruviform pin 更新 discovery（c6d87d19 → 29ee7958）"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  changes:
    added: []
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
    - "docs/specs/sv28-ruviform-pin-29ee7958.md"
    - "docs/designs/sv28-ruviform-pin-29ee7958.md"
  verifies: []
  verified-by: []
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/ruviform-29ee7958-diff-review.md"
    - "evidence/sv28/ruviform-29ee7958-measurements.txt"
  defers: []
  deferred-by: []
---

# SV#28 Ruviform pin 更新 discovery（c6d87d19 → 29ee7958）

## 概要

dispatch 時点に再測定した ruviform `origin/main` HEAD `29ee79587b4c80327e7a6532722a7a519a976c52` を candidate とし、synvelis `Cargo.lock` の before revision `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` からの fast-forward 34 commits を評価した。本 range の中心は、plugin process outcome / endpoint detach receipt の additive な observability、L1 test oracle の修正、WASAPI/CPAL timestamp contract の修正、rf#1118 diagnostic probe 群である。公開 API の破壊的変更は確認できず、wire version は before/candidate とも 13 だった。

## 実測値

| 項目 | 値 |
| --- | --- |
| synvelis base / `origin/main` | `bc61c936829b17678a24ac96cf26ae07f0c0001e` |
| before ruviform rev | `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` |
| candidate ruviform rev | `29ee79587b4c80327e7a6532722a7a519a976c52` |
| candidate short8 | `29ee7958` |
| range | `c6d87d19..29ee7958` |
| commit count | 34 |
| lockfile ruviform sources | 36（before/after とも） |
| upstream overall diff | 348 files, +3,185,942 / −976 |
| upstream `crates/` diff | 30 files, +10,478 / −477 |
| wire version | before/candidate とも 13 |

検証中に upstream `origin/main` は `9a96500573b49cb1e300b0be3cf71ccf3f505094` へ 1 commit 進んだ。差分は upstream SysVAD comparison tool/docs/evidence のみで Rust dependency 入力を含まないため、本 slice は dispatch-time candidate `29ee7958` を freeze し、次回 rev-watch に残す。

## 依存木交差

synvelis lockfile に入る変更 crate は `ruviform-audio-device`、`ruviform-audio-plugin-bridge`、`ruviform-audio-test`、`ruviform-plugin-host`、`ruviform-plugin-test-vst3`、`ruviform-plugin-test-clap`、`ruviform-ui-gpui` である。`ruviform-midi-device`、driver `rvf-virtual-audio`、upstream tools/workflows/docs/evidence は Cargo compile の直接入力ではない。

## 主要変更と採否

| upstream 変更 | consumer 影響 | 本 slice の判断 |
| --- | --- | --- |
| #1133 process outcome observability。`ProcessOutcomeReport`、provenance、overflow counter を追加 | additive。synvelis の利用は 0 件 | pin の一部として採用し、新規 API の consumer 利用はしない |
| #1138 L1 endpoint detach receipt。opaque token と bounded receipt を追加 | additive。synvelis の利用は 0 件 | pin の一部として採用し、新規 API の consumer 利用はしない |
| #1127/#1139 L1 test oracle と delivery budget | test fixture artifact の挙動に関係する | dedicated lane で非回帰を確認する |
| #1143/#1149 audio callback timestamp contract 修正 | synvelis recording は `frame_position` 優先で、既存 fault 写像と整合する | source 適応なしで採用。実機/endpoint run は後続 |
| rf#1118 probes、vendored CPAL、SysVAD comparison | upstream diagnostic lane。synvelis lock の cpal は crates.io `0.18.2` のまま | consumer 採用しない |
| #1126 real Input GUI-L2 focus 修正 | `ruviform-ui-gpui` の real-window harness 修正。headless compile に破壊はない | pin の一部として採用。Input widget 採用はしない |
| driver/MIDI/docs/evidence | `ruviform-midi-device` は lockfile 外、driver/tools は dependency 外 | capability 差分として記録のみ |

## 既存 API 差分の扱い

ruviform #1020 bus enumeration、#912 ParamNotice、#999 Input widget、#1022 provisioning primitive はいずれも before rev の ancestor である。task spec の 36 fixture は 36/36 が既に `Option<&[BusDescriptor]>` シグネチャを持ち、本 slice で fixture 編集は不要だった。新 API の採用、production 設計変更、CI/workflow 追加は行わない。

## lockfile 期待差分

scoped `cargo update` 後の `Cargo.lock` 差分は 36 source fragment の `-`/`+` 72 行だけで、無関係な crates.io version drift、新規 package、依存リスト変更はない。`Cargo.toml` に恒久 `rev` は書かない。

## 採用条件

lease 内適応の要不要判断が完了し、必須 canonical lane が pass すれば採用する。cross-consumer tuple、3OS main CI、Windows GUI-L2/EXT-L3、実機、provisioned endpoint、manual workflow は `NotRun` または後続 slice とする。Issue #28 は close しない。
