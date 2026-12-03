# Verification — synvelis#808 render_policy VCS Safe Apply slice

Date: 2026-12-03。Slice: typed diff の Project singleton `render_policy` change を Safe Apply で opaque exact transplant する capability。canonical 検証は `mise run` 経由。branch base / 最終検証時点の `origin/main` は `fac3472f86c5b731878933a7643e16f4a6ef4452` であり、branch はその直上に本 slice 差分を載せている（追加 merge 不要）。Cargo.lock Ruviform pin `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` は変更なし。

## 計測環境

| 項目 | 値 |
| --- | --- |
| OS / FS | Windows 11 x64 / NTFS |
| Toolchain | rustc 1.99.1（`58cf8f9c3`・2026-10-13）、git 2.54.0.windows.1 |
| Project schema | v16（`Project::render_policy` は v15 で永続化済み） |
| Diff policy | `DIFF_POLICY_VERSION = 5`（compare coverage は変更せず） |

## 実行結果（実測）

| コマンド | OS | exit code | 結果 |
| --- | --- | ---: | --- |
| `mise run fmt-check` | Windows 11 | 1 | **Fail（環境問題）** — `cargo fmt --all` が Windows CreateProcess 上限を超える単一コマンドラインを作り、`ファイル名または拡張子が長すぎます。 (os error 206)` で rustfmt 起動前に停止。未変更ツリーでも再現する既知の tooling 問題であり、Pass とは記録しない。lease 外 `mise.toml` は非変更 |
| `mise run check synvelis-project` | Windows 11 | 0 | Pass（`--locked --all-targets`） |
| `mise run lint synvelis-project` | Windows 11 | 0 | Pass（clippy `-D warnings`）。初回 run は自分の `write_entity` 行数超過と needless pass-by-value で exit 101。helper 分離・参照化で修正し、最終 tree で exit 0 |
| `mise run test synvelis-project` | Windows 11 | 0 | Pass — 全 suite 緑。`vcs02_render_policy_diff` 6/6、`vcs05_apply` 14/14、`vcs06_apply_matrix` 10/10、`vcs06_render_policy_matrix` 9/9 を含み、journal/undo/replay の既存 suite 非回帰 |
| `mise run test-rt` | Windows 11 | 0 | Pass — workspace の `rt_` filter suite 緑 |
| `mise run build synvelis-project` | Windows 11 | 0 | Pass |

## 補助証拠（canonical = mise）

- `cargo fmt -p synvelis-project -- --check` — exit 0 / diff 0。`fmt-check` の Windows `os error 206` に対する package 単位の代替観測であり、canonical fmt-check の Fail を隠さない。
- `cargo test -p synvelis-project --test vcs06_render_policy_matrix` — 9 passed（targeted run）。

## Case 判定（ledger 対応）

| Case | 判定 | 根拠 |
| --- | --- | --- |
| VCS-APPLY-11 render_policy | **Pass** | `render_policy_real_emitted_change_applies_representative_presence_branches` — real emitted typed change で absent→present / present→absent / present→different present が `Applied`、live policy が after projection と一致、Applied retry が `Replayed`、追加 undo step なし、undo/redo で before/after presence を往復。`render_policy_and_name_in_one_emitted_change_apply_atomically` — `name`+`render_policy` mixed evidence が 1 apply で atomic。`render_policy_stale_target_fingerprint_fails_closed` — intent 後の drift で `FingerprintMismatch`、live/revision 不変。`render_policy_apply_with_missing_contextual_target_fails_closed` — selection 外 contextual target 欠落で `TargetMissing`、policy 不変。`render_policy_nested_shape_is_rejected_without_partial_apply` — `render_policy.render.tail` の内部 path shape で `UnsupportedField`、policy 不変。`render_policy_mixed_with_non_whitelisted_project_field_rejects_without_partial_apply` — ppqn 混在で `UnsupportedField`、policy/ppqn 不変 |
| VCS-DIFF-12 render_policy | **Pass（非回帰）** | compare coverage / `DIFF_POLICY_VERSION=5` / persistence boundary pin を変更していない。`vcs02_render_policy_diff` 6/6、`render_policy_only_difference_is_typed_change`・`render_policy_aa_equal_is_fast_path` は引き続き緑 |
| VCS-RESTORE-11 render_policy | **Pass（非回帰）** | `restore_as_copy_preserves_render_policy_verbatim` は変更せず緑 |

## 正直な境界記録（persistence boundary）

`Some(Value::Null)` は現行 serde/persistence round-trip で `None` に collapse する。本 slice は `project.rs` storage contract を変更しないため、real snapshot pipeline 経由の null-present presence round-trip は apply capability の保証外である。compare の encoding-level pin `render_policy_some_null_collapses_at_persistence_boundary` は弱めていない。apply の保証は snapshot projection に到達した exact `None` / `Some(Value)` の transplant に限定される。

## NotRun / 対象外

- `mise run test-msrv` — **NotRun**（POLICIES.md §5・指定どおり Daily CI に委譲）。
- `*-full` / Feature Matrix / 3OS 横断 / 実 GUI・実 provider/remote・plugin host・実 render backend・consumer precision — 本 slice の対象外。
- merge engine / 3-way semantic merge、render policy の意味解釈・validation・render 実行、VCS Writer/Push/Sync、GUI/UX — 非目標。
- docs index（`docs/**/README.md`）— 契約どおり未同期のまま。Coordinator が統合時に整備する。
