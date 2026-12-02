# TIM-04 offline export 検証記録

- OS-L1: Windows x86_64 (`x86_64-pc-windows-msvc`)、Rust `1.99.1`、mise `2026.11.2`。
- 開始 base: `27ef03b84cefda1fad6ef2216fdf9b177612897f`（PR #780 merge 後の worktree head）。
- 検証対象のコード head: `f4b50b410a89cda3d1c0a4dbdcc375893b766e46`。その後のコミットは docs / evidence のみ。最終公開 head は PR 本文を参照。
- Ruviform resolved rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。`ruviform-plugin-core` は同じ locked revision の workspace 依存として解決された。

| コマンド | OS | Exit | 結果 |
| --- | --- | ---: | --- |
| `mise run fmt-check` | Windows x86_64 | 1 | InfrastructureFailure: workspace `cargo fmt --all` が `os error 206`（コマンドライン長上限）で rustfmt 実行前に失敗 |
| `mise exec -- cargo fmt -p synvelis-render -- --check` | Windows x86_64 | 0 | Pass: package-scoped fallback のみ |
| `mise run check synvelis-render` | Windows x86_64 | 0 | Pass |
| `mise run lint synvelis-render` | Windows x86_64 | 0 | Pass: warnings denied |
| `mise run test synvelis-render --test tim04_offline_export` | Windows x86_64 | 0 | Pass: 8 cases |
| `mise run test synvelis-render` | Windows x86_64 | 0 | Pass: 118 cases、失敗・ignored ともに 0 |

format の代替結果は workspace canonical fmt の Pass ではない。lint は最初の `assert_is_empty` 指摘を修正した後、表の exit 0 を確認した。`Cargo.lock` は `synvelis-render` の dependency list に `ruviform-plugin-core` 1 行だけを追加する最小更新。

Runtime Verification は public headless export で、AC1 の WAV publish、独立 readback oracle、並列経路、compile 時の拒否に加えて、AC2 の frame 137/2048/5000 event delivery、seek 後 transport、空 program の従来挙動、invalid/install/seek-play failure を確認した。既存非回帰は full package test に含まれる `l2_e2e`（no-plugin export、`OnePole` PDC、`Delay` tail）と `sf03_render`（no-host / non-`Verified` の typed refusal）が Pass。Formal Verification は別の証明を追加しておらず `NotRun`。

AC2 の Pass は headless event-install contract の証拠であり、real ABI/scoped offline equivalence の証拠ではない。AC3 digest/scope/provenance 照合と AC4 real VST3/CLAP full export は今回の変更範囲では `Deferred`・`NotRun`。ローカル OS-L1 は変更範囲の検証であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。
