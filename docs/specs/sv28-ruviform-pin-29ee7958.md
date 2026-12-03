---
id: "SPEC-6tYY13RWfOM8WHVKjIWqJHKpb"
type: "spec"
status: "approved"
title: "SV#28 Ruviform pin 更新仕様（c6d87d19 → 29ee7958）"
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
  implemented-by:
    - "docs/designs/sv28-ruviform-pin-29ee7958.md"
  depends-on:
    - "docs/discovery/sv28-ruviform-pin-29ee7958.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-29ee7958.md"
  derived-by:
    - "docs/designs/sv28-ruviform-pin-29ee7958.md"
    - "docs/test-specs/sv28-ruviform-pin-29ee7958.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-29ee7958.md"
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "evidence/sv28/ruviform-29ee7958-diff-review.md"
  defers: []
  deferred-by: []
---

# SV#28 Ruviform pin 更新仕様（c6d87d19 → 29ee7958）

## Purpose

synvelis の ruviform pin を `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` から `29ee79587b4c80327e7a6532722a7a519a976c52` へ前進させ、plugin/audio/UI の upstream 修正を lockfile-primary の依存として取り込む。新規 observability API や upstream diagnostic tooling の consumer 採用は行わず、pin 追従に必要な非回帰だけを確認する。

## Feature

- Feature: Ruviform 継続追従 pin update slice。
- 対象: `Cargo.lock`、`ui/vendor/ruviform` 生成物、frontend build 生成物、本 slice の docs/evidence。
- 非対象: `Cargo.toml` / `mise.toml`、production source、CI/workflow、docs index、provisioned endpoint 実走、cross-consumer tuple。

## Rules

| # | Rule |
| --- | --- |
| R1 | candidate は dispatch 時点に再解決した ruviform `origin/main` HEAD `29ee79587b4c80327e7a6532722a7a519a976c52` とする |
| R2 | `Cargo.toml` に恒久 `rev` を書かず、`Cargo.lock` を scoped `cargo update` でのみ更新する |
| R3 | 36 件の ruviform lockfile source は同一 SHA `29ee79587b4c80327e7a6532722a7a519a976c52` を指す |
| R4 | lockfile 差分は ruviform source fragment の必要最小限とし、無関係依存を更新しない |
| R5 | #1020 bus enumeration は before rev に既存であることを確認し、fixture signature を旧形式へ戻さない |
| R6 | #1133/#1138 の新規 observability API、rf#1118 diagnostic tooling、SysVAD comparison workflow は本 slice で consumer 採用しない |
| R7 | audio timestamp contract 差分は consumer の `frame_position` 優先経路と fault 写像へ整合するかを評価する |
| R8 | vendor は `mise run sync-ui-deps` で lockfile revision へ同期し、生成物を commit しない |
| R9 | 必須 canonical lane の結果を exit code とともに記録し、NotRun/Deferred を Pass と混同しない |

## Examples

- 正常系: `check-ruviform-rev` が `resolved 29ee7958… (36 lockfile sources, lockfile-primary, REV match)` を返し、各 lane が終了コード 0。
- 異常系: lockfile に無関係な依存更新が混入した場合は採用せず、scoped update 手順をやり直す。

## Guarantees

- pin は lockfile-primary で単一 SHA。
- upstream wire version は before/candidate とも 13 で、runner/test fixture/host は同一 lockfile から build される。
- upstream provisioned Pass や upstream diagnostic Pass を synvelis consumer Pass に転用しない。
- rollback 手順と未実行理由を evidence に残す。

## Non-goals

- `mise run test-recording-real-input` と `mise run test-recording-virtual-endpoint`。
- synvelis#115 Slice B の consumer workflow、manual provisioned run、EXT-L3 evidence。
- `ProcessOutcomeReport`、`EndpointDetachReceipt`、rf#1118 diagnostic probe、SysVAD comparison workflow の consumer 採用。
- ruviform #219/#294・AudioLens #127 への tuple 提出、3OS main CI、Windows GUI-L2/EXT-L3、実機/実 GUI/市販 plugin。
- Issue #28 の close。

## Risk

upstream main は verification 中にも前進し得る。本 slice は dispatch-time candidate を freeze し、後続 commit を次回 rev-watch の先頭差分として残す。freeze 判断を記録しないと、検証済み SHA と最新 upstream の差分が未追跡になる。
