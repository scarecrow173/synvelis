# sv28 validation summary

- OS/Arch: Windows x86_64（`x86_64-pc-windows-msvc`）
- target ruviform SHA: `ef848f5c12a7b31a86c4c8a7196c22a1517a1f11`
- integrated synvelis main: `ff871dbe3a7129b922c98ef0d257709881b69cfc`
- merged combination: merge commit `10ad10a517bd490d07ef8d763b5183102e2cea89`、canonical validation target `6a30111c8757a648b8545bc491f7bd64860dd22e`（merge 後の test-spec evidence path 修正を含む）
- 検証方法: 長い Orca worktree path ではなく、実体 directory `G:\sv28v` の fresh short-path git worktree で実行。junction/subst ではないため cargo metadata canonical path も短く、前回の Windows `os error 206` を回避した。
- ローカル検証であり、merge 後対象 SHA の 3OS CI / consumer-verify tuple ではない。

## verify-full 本体完了証拠

`mise run verify-full` は exit 0。log には `[fmt-check] cargo fmt --all -- --check`、`[check-full] cargo check --workspace --all-targets --locked`、`[lint-full] cargo clippy --workspace --all-targets --locked -- -D warnings`、`[test-full] cargo test --workspace --locked` の開始 marker が順に記録され、最後まで完了した。本体未開始の InfrastructureFailure ではない。抜粋は `evidence/sv28/verify-full-short-path-excerpt.txt`、lane 実行記録は `evidence/sv28/canonical-validation-ff871dbe.tsv`。

## canonical lanes

| # | canonical command | exit | verdict | 記録 |
| --- | --- | ---: | --- | --- |
| 1 | `mise run sync-ui-deps` | 0 | Pass | vendor を target SHA へ再生成 |
| 2 | `mise run check-ruviform-rev` | 0 | Pass | lock/vendor/frontend manifest 整合 |
| 3 | `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor` | 0 | Pass | vendor REV 必須モード |
| 4 | `mise run verify-full` | 0 | Pass | fmt/check/lint/test 本体が開始・完了 |
| 5 | `mise run test-rt` | 0 | Pass | RT filter lane 完走 |
| 6 | `mise run check-headless-deps` | 0 | Pass | GUI/GPU/WebView 混入なし |
| 7 | `mise run test-tim04-real-abi` | 0 | Pass | 8 passed / 0 failed / 0 ignored。artifact-dependent test を実走 |
| 8 | `mise run test-tim04-l1` | 0 | Pass | 4 passed / 0 failed / 0 ignored。runner/fixture を実走 |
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
| 19 | `mise run test-app-gpui` | 0 | Pass | GPUI-simulated tests pass（最後の shell suiteは 27 passed）。実 GUI/pixel evidence ではない |
| 20 | `mise run lint-recording-real-input` | 0 | Pass | compile/lint のみ。実 device test ではない |
| 21 | `mise exec -- prek run --all-files` | 0 | Pass | 全衛生 hook pass |

skip/env missing を Pass にしていない。TIM-04 lane は dedicated mise task が fixture/runner を build し、ignored test を実行した。

## 補助コマンド（canonical ではない）

- `cargo test --locked -p synvelis-player --test tim04_plugin_state`: 以前の long-path run で exit 0、12 passed / 0 failed。canonical 判定には使っていない。
- `mise run lint synvelis-player`: 以前の long-path run で exit 0。canonical 判定には使っていない。
