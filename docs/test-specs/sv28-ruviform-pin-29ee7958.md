---
id: "TSPEC-hRhe9SmlpSoeZNMNu9PU2gYQQ"
type: "test-spec"
status: "approved"
title: "SV#28 Ruviform pin 更新 検証仕様（c6d87d19 → 29ee7958）"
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
  depends-on:
    - "docs/specs/sv28-ruviform-pin-29ee7958.md"
  blocks: []
  supersedes: []
  superseded-by: []
  related: []
  refines: []
  refined-by: []
  derives-from:
    - "docs/specs/sv28-ruviform-pin-29ee7958.md"
    - "docs/designs/sv28-ruviform-pin-29ee7958.md"
  derived-by: []
  verifies:
    - "docs/specs/sv28-ruviform-pin-29ee7958.md"
    - "docs/designs/sv28-ruviform-pin-29ee7958.md"
  verified-by: []
  references:
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "tools/check-headless-deps.mjs"
    - "mise.toml"
    - "evidence/sv28/ruviform-29ee7958-diff-review.md"
    - "evidence/sv28/ruviform-29ee7958-validation-summary.md"
  defers: []
  deferred-by: []
---

# SV#28 Ruviform pin 更新 検証仕様（c6d87d19 → 29ee7958）

## Purpose

pin 更新が lockfile/vendor の単一 SHA 契約を保ち、workspace compile、RT、headless dependency、plugin L1、UI、native/GPUI、recording real-device compile surface、repository hygiene で非回帰であることを canonical mise lane で検証する。provisioned endpoint、実機、実 GUI、cross-consumer、merge 後 CI は本 slice の検証対象外として `NotRun` を明示する。

## Feature

- Feature: Ruviform pin update `c6d87d19` → `29ee7958`。
- 検証対象: `Cargo.lock` 36 source、`ui/vendor/ruviform` REV、workspace、RT、headless dependency、TIM-03 L1、UI、native/GPUI app、real-device compile surface、prek hook。

## Rules

| # | Rule | 検証方法 |
| --- | --- | --- |
| R1 | lockfile 36 source が `29ee7958…` の単一 SHA | `mise run check-ruviform-rev` |
| R2 | vendor REV が lockfile と一致 | `mise run sync-ui-deps` 後の R1 |
| R3 | workspace fmt/check/lint/test が通過 | `mise run verify-full` |
| R4 | RT/no-alloc/no-block 経路が非回帰 | `mise run test-rt` |
| R5 | headless dependency 契約が非回帰 | `mise run check-headless-deps` |
| R6 | TIM-03 L1 runner artifact 経路が非回帰 | `mise run test-tim03-l1` |
| R7 | UI frontend が typecheck/test/build 通過 | `mise run check-ui` / `mise run test-ui` / `mise run build-ui` |
| R8 | native app surface が compile/lint/build 通過 | `mise run check-app-native` / `lint-app-native` / `build-app-native` |
| R9 | GPUI test surface が compile/lint/test 通過 | `mise run check-app-gpui` / `lint-app-gpui` / `test-app-gpui` |
| R10 | real-device compile surface が非回帰 | `mise run lint-recording-real-input`（実行はしない） |
| R11 | repository hygiene が通過 | `mise exec -- prek run --all-files` |
| R12 | 実行しない gate を正直に記録 | evidence/PR で NotRun/Deferred と理由を記載 |

## Examples

- 正常系: `check-ruviform-rev` が `REV match`、各 lane exit 0。
- 異常系: compile/lint/test の失敗が upstream API/behavior diff に起因する場合は lease 内で最小適応する。lease 外変更が必要なら Coordinator へ確認する。
- Windows 長パスで `cargo fmt` が os error 206 のまま起動しない場合は、本体未開始の環境失敗と pin 起因の失敗を分けて記録し、同一 base/同一 pin 差分の short-path validation root で canonical lane を実行する。

## Guarantees

- canonical lane と補助コマンドを区別する。
- `test-recording-virtual-endpoint` の exit 0/NotRun を Pass にしない。
- upstream rf#1118/SysVAD evidence を synvelis consumer Pass に転用しない。
- 実機録音、virtual endpoint provisioning、実 GUI、実 plugin、cross-consumer tuple、3OS main CI は Pass と記載しない。

## Non-goals

- `mise run test-recording-real-input`。
- `mise run test-recording-virtual-endpoint`。
- synvelis#115 Slice B の consumer workflow、manual provisioned run、EXT-L3 evidence。
- 実 OS Window、実 Plugin Editor/Native Dock、物理 Audio/MIDI 機材、市販 plugin。
- ruviform #219/#294・AudioLens #127 への tuple 提出。
- merge 後 main SHA の 3OS CI / Daily Full CI 統合検証（Coordinator が確認）。

## Risk

- `verify-full` は workspace 非回帰の下限であり、external runtime gate の代用ではない。NotRun/Deferred を分離する。
- post-dispatch upstream drift は candidate freeze で扱う。freeze 記録がないと検証対象 SHA が追跡できない。
