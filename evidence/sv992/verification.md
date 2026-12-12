# sv992 — Rust toolchain pin の mise.toml 一本化 verification record

Issue `scarecrow173/synvelis#992` の検証記録。Rust toolchain pin を
`mise.ci.toml`（CI 専用）から `mise.toml` `[tools]` へ移し、
`mise.ci.toml` / `mise.ci.lock` を削除した。開発 lane と CI
（`MISE_ENV=ci`）が同一 pin（rust 1.99.0、components: rustfmt, clippy）
を使い、ambient toolchain の drift に影響されないことを確認する。

- Date: 2026-12-13
- OS: Windows 11 x86_64（Orca worktree `sv992-toolchain-pin`）
- 変更対象: `mise.toml` / `mise.lock` / `mise.ci.toml`(削除) /
  `mise.ci.lock`(削除) / `ci.yml` env コメント / `AGENTS.md` /
  `POLICIES.md` / `docs/knowledge/*`。製品コードは変更していない

## 変更内容

- `mise.toml` `[tools]` に `rust = { version = "1.99.0", components = ["rustfmt", "clippy"] }` を追加し、
  「通常開発は環境導入済みの rust を使う」旨の旧コメントを新設計の説明へ更新。
- `mise.ci.toml`・`mise.ci.lock` を削除（CI 専用 pin の置き場を解消）。
- `mise lock` で `mise.lock` を再生成。差分は `[[tools.rust]]` 追加のみ
  （旧 `mise.ci.lock` と同一 specifiers/options）。
- `MISE_ENV=ci` の Cargo `ci` Profile 選択・`CARGO_INCREMENTAL=0` の
  task template は不変更。toolchain 解決は開発と同一 pin で no-op。

## pin 解決の証拠

ambient toolchain は drift した状態を再現確認済み: project 外では
global mise config（`rust = "latest"`）由来の rustc 1.100.1 が解決される。

| command | cwd | 結果 |
| --- | --- | --- |
| `mise install` | worktree | Pass（rust@1.99.0 already installed、16/16 tools） |
| `mise exec -- rustc --version` | worktree | `rustc 1.99.0 (b940084d7 2026-09-28)` |
| `mise exec -- cargo --version` | worktree | `cargo 1.99.0 (5f94df478 2026-08-27)` |
| `MISE_ENV=ci mise exec -- rustc --version` | worktree | `rustc 1.99.0 (b940084d7 2026-09-28)` |
| `MISE_ENV=ci mise run -n check-full` | worktree | `cargo check --workspace --all-targets --locked --profile ci` へ展開（CI 挙動不変） |
| `MISE_ENV=ci mise run -n test-msrv` | worktree | `mise exec rust@1.89.0 -- cargo test --workspace --locked --profile ci` へ展開 |
| `mise exec rust@1.89.0 -- rustc --version` | worktree | `rustc 1.89.0 (29483883e 2025-08-04)`（MSRV lane 非破壊） |
| `rustc --version`（bare） | `~`（project 外） | `rustc 1.100.1 (20ddd0171 2026-11-25)`（ambient drift の対照） |

## 正規 lane（pinned toolchain）

`mise run verify-full`（= `fmt-check` + `check-full` + `lint-full` +
`test-full`、dev profile・`CARGO_INCREMENTAL` 既定）を worktree で実行し、
全 lane Pass。toolchain は `mise exec -- rustc --version` =
`rustc 1.99.0 (b940084d7 2026-09-28)`（cargo 1.99.0）。

| lane | command（展開） | 結果 |
| --- | --- | --- |
| `mise run fmt-check` | `node tools/cargo-fmt-batched.mjs --check`（418 target roots） | Pass |
| `mise run check-full` | `cargo check --workspace --all-targets --locked` | Pass（dev profile、1m40s） |
| `mise run lint-full` | `cargo clippy --workspace --all-targets --locked -- -D warnings` | Pass（warning 0、57.76s） |
| `mise run test-full` | `cargo test --workspace --locked` | Pass（test profile compile 15m51s、全 test binary 0 failed・426 suite、ignored は既存の opt-in のみ） |

slice56/57 で報告された ambient rustfmt 1.11.0 の pre-existing
`src/id.rs` fail・test binary の STATUS_ACCESS_VIOLATION・clippy 新 lint
発火（`needless_range_loop`/`doc_markdown`）は、pinned 1.99.0（CI と同一）
では再現しなかった。
