# Verification — synvelis#97 VCS-06 render_policy fixture matrix slice

Date: 2026-12-03. Slice: schema v15 `Project::render_policy`（opaque JSON）の
VCS-06 fixture matrix 拡張（正直記録型 — `src/` 変更なし）。
Canonical 検証は `mise run` 経由。base: `origin/main` @
`74a835823db8f8eb88d69252609124474dd0b5f6`、最終検証前に
`00f58e14`（#791）を merge 取り込み済み（lease 外との重なりなし）。
Cargo.lock Ruviform pin `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
（変更不要・差分なし）。

## 計測環境

| 項目 | 値 |
| --- | --- |
| Synvelis SHA | `74a83582` + 本 slice 差分 + merge `00f58e14`（ledger/impl-ir に同記録） |
| OS / FS | Windows 11 x64 / NTFS |
| Toolchain | rustc 1.99.1（`58cf8f9c3`・2026-10-13）、git 2.54.0.windows.1 |
| Project schema | v16（`SCHEMA_VERSION = 16`、`Project::render_policy` は v15 で永続化済み — synvelis#518） |
| Diff policy | `DIFF_POLICY_VERSION = 4` |

## 実行結果（実測・最終 merged tree）

| コマンド | OS | exit code | 結果 |
| --- | --- | ---: | --- |
| `mise run fmt-check` | Windows 11 | 1 | **Fail（環境問題）** — `cargo fmt --all` が workspace 全ファイルを単一 rustfmt コマンドライン（3.5 万文字超）へ連結し、Windows CreateProcess 上限 32767 文字を超え `os error 206` で起動停止。新規 test file を外した未変更ツリーでも再現（既存環境/tooling 問題。merged PR #787 で同 failure が記録済み）。lease 外 `mise.toml` は非変更 |
| `mise run check synvelis-project` | Windows 11 | 0 | Pass（`--locked --all-targets`） |
| `mise run lint synvelis-project` | Windows 11 | 0 | Pass（clippy `-D warnings`） |
| `mise run test synvelis-project` | Windows 11 | 0 | Pass — 全 suite 緑。`vcs06_render_policy_matrix.rs` 4 tests を含み既存 vcs06 suite 非回帰 |
| `mise run test-rt` | Windows 11 | 0 | Pass |
| `mise run build synvelis-project` | Windows 11 | 0 | Pass |
| `mise exec -- prek run --all-files` | Windows 11 | 0 | Pass |

## 補助証拠（canonical = mise）

- `cargo fmt -p synvelis-project -- --check` — clean（diff 0。
  fmt-check 環境 failure に対する package 単位の代替観測。
  新規 test file は rustfmt 適用済み）。
- `cargo test -p synvelis-project --test vcs06_render_policy_matrix`
  — 4 passed（targeted run）。
- doc_status lint（`doc_status.js lint --json`）— 本 slice 新規 docs の
  blocking findings は 8 件。内訳: index-missing-entry 3 件
  （docs index は Coordinator が統合時に整備するため契約どおり許容）、
  legacy-corpus-doc 5 件（Coordinator 指定の legacy chain 形式に固有。
  merged 済み cb-06/variant slice と同じ systemic 分類）。
  invalid-id-prefix・legacy-relation-field・missing-lifecycle は
  frontmatter 修正で解消済み。corpus baseline（本 slice 新規分を除く）
  は不変。

## NotRun

- `mise run test-msrv` — **NotRun**（POLICIES.md §5・ユーザー指定どおり
  Daily CI（daily-ci→ci.yml）へ委譲。必須検証に含めない）。
- `*-full` / Feature Matrix / 3OS 横断 / 実 GUI・実 OS・実
  provider/remote・plugin host・RT render・consumer precision・
  CI gate — タスク指定により対象外（外部 gate・後続 slice）。
- `render_policy` の意味解釈・validation・render 実行 — opaque JSON
  のまま対象外。

## Case 判定（ledger 対応）

| Case | 判定 | 根拠 |
| --- | --- | --- |
| VCS-DIFF-12 render_policy | `Blocked` | `render_policy_only_difference_is_compare_surface_gap` — nested opaque JSON（object/array/number/string/boolean）の render-policy-only 差分で before/after の `identity.digest` が異なり、`render_policy` を除いた project が一致することを確認したうえで、policy v4 `compare_snapshots` が AB/BA とも 0 typed change・0 unresolved の `Equal`/`Complete` を返す現行観測を pin。`render_policy_aa_equal_is_fast_path_not_gap` で AA（同一 bytes の fast path）と区別。`ProjectMetaAdapter` が name/ppqn/tempo_map のみ比較する compare-surface gap（`docs/discovery/render-policy-vcs-diff-gap.md`）。正しい semantic equality とは記録しない |
| VCS-RESTORE-11 render_policy | `Pass`（実測どおり） | `restore_as_copy_preserves_render_policy_verbatim` — `RestoreOutcome::Published` + HEAD→snapshot→envelope readback で `render_policy` の JSON 等価・serialized bytes 等価。project copy は `project_id` 再採番を除き source projection と一致。source project/revision/history/saved state 不変。headless lane のみの Pass であり real OS/plugin/consumer 受入を意味しない |
| VCS-APPLY-11 render_policy | `Unsupported` | `render_policy_field_evidence_is_fail_closed_unsupported` — real diff が render-policy change を emit しない（0 change）ことを確認したうえで、公開型で構成した synthetic Project singleton `render_policy` field evidence が `ApplyError::UnsupportedField { kind: Project, field: "render_policy" }` で拒否され、live project・live revision・undo history 無変更・journal terminal `Failed` を pin。render-policy apply capability は実装されていない。synthetic change は現行 diff output ではない |

## merge compensation の参照 evidence

`merge/engine.rs` は既存の defensive guard として、Project domain が
merge scope に入り base/ours/theirs の `render_policy` が異なる場合に
`render-policy-not-in-vcs02-projection` の `PartialProjection` を
fail-closed に emit する。本 slice は merge 仕様・契約 test を変更せず、
この guard を downstream compensation の前提 evidence として参照する
だけである。diff coverage の代替ではない。
