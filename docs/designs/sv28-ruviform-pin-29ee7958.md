---
id: "DESIGN-oUrOomvnZMA5AM8kCylUEWGZH"
type: "design"
status: "approved"
title: "SV#28 Ruviform pin 更新設計（c6d87d19 → 29ee7958）"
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
  implements:
    - "docs/specs/sv28-ruviform-pin-29ee7958.md"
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
    - "docs/discovery/sv28-ruviform-pin-29ee7958.md"
    - "docs/specs/sv28-ruviform-pin-29ee7958.md"
  derived-by:
    - "docs/test-specs/sv28-ruviform-pin-29ee7958.md"
  verifies: []
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-29ee7958.md"
  references:
    - "Cargo.toml"
    - "Cargo.lock"
    - "tools/check-ruviform-rev.mjs"
    - "tools/sync-ruviform-ui.mjs"
    - "evidence/sv28/ruviform-29ee7958-diff-review.md"
  defers: []
  deferred-by: []
---

# SV#28 Ruviform pin 更新設計（c6d87d19 → 29ee7958）

## 概要

`Cargo.lock` の ruviform 36 source を `29ee79587b4c80327e7a6532722a7a519a976c52` へ scoped に更新する。本 range の公開面は additive な observability が中心で、bus enumeration 破壊的変更は before rev に既に含まれる。したがって production/test source の適応は行わず、compile/test/runtime oracle で非回帰を確認する。

## Context

- ruviform git 依存は `main` 追従で、解決 revision は `Cargo.lock` が保持する。
- before rev は #1020、#912、#999、#1022 を既に含む。本 range で wire version は 13 のままである。
- #1143/#1149 は callback timestamp の意味を修正する runtime contract 差分であり、compile API diff ではない。
- synvelis recording の input adapter は `frame_position` を優先し、`Xrun` と `ClockDiscontinuity` を別 fault bit へ写像する。

## Scope

### In Scope

- scoped `cargo update` による `Cargo.lock` 更新。
- `mise run sync-ui-deps` による vendor 再同期。
- upstream API/behavior diff の評価と、必要な場合の lease 内最小適応。
- 必須 canonical lane 実行と evidence/doc chain 記録。

### Out of Scope

- `Cargo.toml`、`mise.toml`、tools、CI、docs index。
- production source、新規 observability API、rf#1118 diagnostic tooling、SysVAD comparison workflow の採用。
- provisioned endpoint 実走、manual workflow、cross-consumer tuple。

## Components and Boundaries

- **lockfile boundary**: `Cargo.lock` の git source fragment だけが変わる。無関係依存 drift を入れない。
- **plugin host boundary**: process outcome / detach receipt は upstream additive vocabulary に留め、synvelis の composition/control surface へ配線しない。
- **recording input boundary**: upstream timestamp contract を consumer fault/frame 配置の前提と突き合わせる。`frame_position` 優先経路を変更しない。
- **generated vendor boundary**: `ui/vendor/ruviform` と frontend dist は生成物で、gitignore 済みのまま commit しない。

## Data and Control Flow

```text
dispatch-time ruviform origin/main = 29ee7958…
  -> scoped cargo update
  -> Cargo.lock 36 source fragments
  -> sync-ui-deps -> ui/vendor/ruviform/REV == candidate
  -> compile/lint/test lanes
  -> diff review + verification evidence
  -> adopt or rollback
```

## 設計判断

| 判断 | 内容 | 根拠 |
| --- | --- | --- |
| candidate 固定 | `29ee7958…` を dispatch 時点 candidate とする | rev-watch を終了可能にし、検証済み SHA と lockfile SHA を一致させる |
| post-dispatch drift の保留 | `9a965005…` は tools/docs/evidence 差分のため採用せず次回へ残す | verification 中に対象を動かさない |
| scoped update | `cargo update -p ruviform-media-core --precise 29ee7958…` で同一 git source を原子更新する | lock diff を ruviform source fragment だけに限定できる |
| fixture 適応なし | task spec の 36 fixture を編集しない | 36/36 が既に `Option<&[BusDescriptor]>` で、#1020 は before rev の ancestor |
| recording 適応なし | `input.rs` / input tests を変更しない | upstream timestamp 修正は consumer の `frame_position` 優先設計と整合する |
| observability API 不採用 | process outcome / detach receipt を production control surface へ配線しない | pin 追従と製品機能採用は別責務である |

## Non-Functional Constraints

- canonical verification は mise task。cargo/git/node 直接実行は補助証拠と明記する。
- 生成物出力先は変更しない。
- rollback は未コミットなら scoped `cargo update -p ruviform-media-core --precise c6d87d19…` を優先する。
- 失敗・未実施を Pass と書かない。

## Risks and Trade-offs

| リスク | 対応 |
| --- | --- |
| upstream moving target | candidate freeze と post-dispatch drift の記録で分離する |
| additive API を実装済み機能と誤解する | docs/evidence/PR で「未採用・候補」と明記する |
| upstream diagnostic evidence を consumer Pass と誤認する | provisioned endpoint と cross-consumer tuple を `NotRun` / 後続 slice と明記する |
| Windows 長パスで cargo fmt が起動しない | short-path validation root で同一 base/同一 pin 差分を検証し、環境要因を証拠化する |
