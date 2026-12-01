# TIM-04 offline export 検証記録

- OS-L1: Windows x86_64 (`x86_64-pc-windows-msvc`)、Rust `1.99.1`、mise `2026.11.2`。
- `git fetch origin` 後の開始 base: `c1d7e978f3217c63136ec31e5e654c3590ed278d`。PR #761 の merge `c1d22983` は ancestor。最終のコード検証開始前に再 fetch し、`origin/main` が同じことを確認した。
- 検証対象のコード head: `deb697f80c7057db4b6addd6ecda29f67c7183ca`。その後のコミットは docs / evidence のみ。最終公開 head は PR 本文を参照。
- Ruviform resolved rev: `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`。同 rev の `GraphProcessor::offline_support` と `OfflineRenderAttestation` に scoped contract がある。

| コマンド | OS | Exit | 結果 |
| --- | --- | ---: | --- |
| `mise run fmt-check` | Windows x86_64 | 1 | InfrastructureFailure: workspace `cargo fmt --all` が `os error 206` |
| `mise exec -- cargo fmt --package synvelis-render -- --check` | Windows x86_64 | 0 | Pass: package-scoped fallback のみ |
| `mise run check synvelis-render` | Windows x86_64 | 0 | Pass |
| `mise run lint synvelis-render` | Windows x86_64 | 0 | Pass: warnings denied |
| `mise run test synvelis-render --test tim04_offline_export` | Windows x86_64 | 0 | Pass: 3 cases |
| `mise run test synvelis-render` | Windows x86_64 | 0 | Pass: 113 cases、失敗・ignored ともに 0 |

focused lane の初回は test fixture の `block_frames` 型不一致で exit 101。型を直した後の結果を表に記載した。format の代替結果は workspace canonical fmt の Pass ではない。

Runtime Verification は public headless export で、AC1 の WAV publish、独立 readback oracle、並列経路、compile 時の拒否を確認した。既存非回帰は `l2_e2e`（no-plugin export、`OnePole` PDC、`Delay` tail）と `sf03_render`（no-host / non-`Verified` の typed refusal）が Pass。Formal Verification は別の証明を追加しておらず `NotRun`。

AC2/AC3/AC4 は今回の変更範囲では `Deferred`・`NotRun`。ローカル OS-L1 は変更範囲の検証であり、統合検証は merge 後の対象 SHA の CI 証拠で判定する。
