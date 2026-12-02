# Verification — CB-06 Strip render cache identity headless slice

Date: 2026-12-03。OS: Windows 11 / x86_64。canonical 検証は `mise run` 経由。base SHA / 測定時 HEAD SHA: `a21262b6fda78743183bd023af4dfb64b588eed2`（evidence  commit 自体の SHA は自己参照できないため、最終 PR head は PR 本文に記録する）。ruviform resolved rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。

## Canonical lane 結果

| コマンド | OS | exit code | verdict | 結果 |
| --- | --- | ---: | --- | --- |
| `mise run fmt-check` | Windows 11 | 1 | Fail | `cargo fmt --all -- --check` がファイル走査前に `os error 206`（ファイル名または拡張子が長すぎます）で停止。未編集の main 側 checkout `G:/repositry/audio-products/synvelis` でも同じ失敗を再現したため、本 slice の差分起因ではない既存インフラ/環境問題。 |
| `mise run check synvelis-project` | Windows 11 | 0 | Pass | type/check 回帰なし。 |
| `mise run lint synvelis-project` | Windows 11 | 0 | Pass | clippy warnings denied 回帰なし。 |
| `mise run test synvelis-project` | Windows 11 | 0 | Pass | `cb06_strip_fields` を含む project suite green。 |
| `mise run check synvelis-render` | Windows 11 | 0 | Pass | `--locked --all-targets` で render crate green。 |
| `mise run lint synvelis-render` | Windows 11 | 0 | Pass | 初回 lint で検出した doc backticks・`map_unwrap_or`・fixture 長・`assert_is_empty` を修正し、再実行で green。`#[allow]` は不使用。 |
| `mise run test synvelis-render` | Windows 11 | 0 | Pass | `cb06_strip_render` 7 件を含む render suite green。 |
| `mise run test synvelis-player` | Windows 11 | 0 | Pass | 下流 player suite green。 |
| `mise run check-headless-deps` | Windows 11 | 0 | Pass | 12 headless crates に GUI framework 依存なし。 |
| `mise exec -- prek run --all-files` | Windows 11 | 0 | Pass | 設定済み hooks 全件 Pass（illegal windows names は対象ファイルなしで Skipped）。 |

## 補助証拠（canonical = mise）

| コマンド | exit code | verdict | 目的 |
| --- | ---: | --- | --- |
| `mise exec -- cargo test -p synvelis-render --test cb06_strip_render` | 0 | Pass | 追加した 7 件だけを個別実行した切り分け証拠。最終状態でも 7/7 Pass。 |
| `mise exec -- cargo fmt -p synvelis-render -- --check` | 0 | Pass | workspace 全体の `cargo fmt --all` が環境起因で停止するため、変更 crate の formatting が rustfmt 1.10.0 stable で clean であることを確認。 |
| `cd /g/repositry/audio-products/synvelis && mise run fmt-check` | 1 | Fail | 未編集 main 側でも同じ `os error 206` が出ることを確認した切り分け。 |

## Headless test 結果

`cb06_strip_render` は 7 件すべて Pass。対象は render recipe/cache identity の headless contract であり、RT render orchestration、実 PCM、実 plugin、GUI、3OS、Exact audition、CB-STRIP-05 RT/PCM oracle は実行していない（NotRun）。これらへ headless Pass を昇格しない。

## 失敗と修正

- `mise run lint synvelis-render` 初回は test 側の clippy 指摘 4 件で exit 101。docs backticks、`map_or_else`、fixture 分割、`assert_eq!(dirty_intervals, Vec::new())` に修正して再実行 exit 0。
- fixture 切り分けでは return bus の選択を ID 順から `BusKind::Return` 検索へ、SendLevel target を手動追加から `AddSend` の自動生成 target 利用へ修正。bus strip の初期 fader base は 1.0 であり、固定値 0.5 ではなく観測した初期値と比較するように修正。いずれも production 契約の失敗ではない。
- `mise run fmt-check` の失敗は自分の変更範囲内の formatting 差分ではなく、main 側でも再現する workspace/環境問題。lease 外の `mise.toml` や formatter 設定は変更していない。
