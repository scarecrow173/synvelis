# sv176 evidence — same-instance editor host

- base SHA（探索時点）: `ff871dbe3a7129b922c98ef0d257709881b69cfc`
- ruviform resolved SHA: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`（最終検証前に `origin/main` `e17bc97e12add700bbee3d648b9ff576921c4b42` / PR #725 を merge）
- OS: Windows 11 x86_64（ローカル worker）
- 範囲: headless deterministic / static native build-link。real GUI evidence ではない。

## 実行済み

| コマンド | exit | 分類 | verdict |
| --- | ---: | --- | --- |
| `mise run check synvelis-app` | 0 | Required | Pass |
| `mise run test synvelis-app --test plugin_dock production_injected_host`（補助絞り込み、canonical は package test） | 0 | Required 補助 | Pass |
| `mise run fmt-check` | 1 | Required | Unsupported: `cargo fmt` 起動時に Windows `os error 206`（ファイル名または拡張子が長すぎます）。変更ファイルは `mise exec -- rustfmt --edition 2024 ...` で個別 formatting 済みだが canonical pass ではない |

## 追加予定・未完了

canonical fmt/check/lint/test/native/gpui/uitest/headless-deps の最終結果は PR 本文の Verification に記録する。real GUI、real child HWND、pixel/input/IME、PD-01〜07、AU 実GUI、市販 plugin、macOS/Linux 実GUIは NotRun/Deferred であり、本 evidence はそれらを Pass にしない。L1 docked/reattach は現行 pin では Unsupported の defined refusal evidence に留める。
