# sv28 validation summary

- OS/Arch: Windows x86_64（`x86_64-pc-windows-msvc`）
- target SHA: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
- integrated synvelis main: `78bbe53830dd2aeb51c7df87795d9350368e5aae`
- ローカル検証であり、merge 後対象 SHA の 3OS CI / consumer-verify tuple ではない。

| # | canonical command | exit | verdict | 記録 |
| --- | --- | ---: | --- | --- |
| 1 | `mise run sync-ui-deps` | 0 | Pass | vendor は target SHA へ再生成。生成物は非 commit |
| 2 | `mise run check-ruviform-rev` | 0 | Pass | lock/vendor/frontend manifest 整合 |
| 3 | `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor` | 0 | Pass | vendor REV 必須モード |
| 4 | `mise run verify-full` | 1 | Fail（環境制約） | 最初の失敗は先頭 `mise run fmt-check` → `cargo fmt --all -- --check` が `ファイル名または拡張子が長すぎます。 (os error 206)`。fmt/check/lint/test 本体未開始。main 短パスでは同一コマンドが通るため、worktree 長パス `G:\orca\workspaces\synvelis\sv28-pin-ef848f5c` 起因の Windows process command-line 制約と判断 |
| 5 | `mise run test-rt` | 0 | Pass | RT filter lane 完走 |
| 6 | `mise run check-headless-deps` | 0 | Pass | GUI/GPU/WebView 混入なし |
| 7 | `mise run test-tim04-real-abi` | 0 | Pass | artifact build 後に 8 passed / 0 failed / 0 ignored。VST3/CLAP fault permission contract を実走 |
| 8 | `mise run test-tim04-l1` | 0 | Pass | artifact/runner build 後に 4 passed / 0 failed / 0 ignored。VST3/CLAP permission matrix を実走 |
| 9 | `mise run test-tim03-l1` | 0 | Pass | 2 passed / 0 failed |
| 10 | `mise run test-pc-c4-l1` | 0 | Pass | binding 2/2、typed rejects 2/2 pass |
| 11 | `mise run check-ui` | 0 | Pass | frontend typecheck/vendor 照合 |
| 12 | `mise run test-ui` | 0 | Pass | headless UI tests |
| 13 | `mise run build-ui` | 0 | Pass | dist manifest 再生成 |
| 14 | `mise run check-app-native` | 0 | Pass | native feature typecheck |
| 15 | `mise run lint-app-native` | 0 | Pass | native feature clippy |
| 16 | `mise run build-app-native` | 0 | Pass | native binary build |
| 17 | `mise run check-app-gpui` | 0 | Pass | gpui-test feature typecheck |
| 18 | `mise run lint-app-gpui` | 0 | Pass | gpui-test feature clippy |
| 19 | `mise run test-app-gpui` | 0 | Pass | GPUI-simulated 27 passed / 0 failed。実 GUI/pixel evidence ではない |
| 20 | `mise run lint-recording-real-input` | 0 | Pass | compile/lint のみ。実 device test ではない |
| 21 | `mise exec -- prek run --all-files` | 0 | Pass | 全衛生 hook pass |

補助コマンド（canonical ではない）:

- `mise run lint synvelis-player`: exit 0。rf#1070 適応 crate の clippy 非回帰。
- `cargo test --locked -p synvelis-player --test tim04_plugin_state`: exit 0、12 passed / 0 failed。mock/in-process unit contract で typed permission denial を確認。
- `cargo check --locked --all-targets -p synvelis-player`: exit 0。

verify-full の fmt 起動失敗は変更内容の失敗ではなく環境制約だが、canonical lane が Pass していない事実は隠さない。TIM-04 artifact-dependent test は ignored のままではなく、dedicated lane が fixture/runner を build して実行した。
