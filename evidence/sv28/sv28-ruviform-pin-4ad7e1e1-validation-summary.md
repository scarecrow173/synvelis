# ローカル検証

- 対象: Ruviform `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`、Synvelis base `6fe19b057cd3c45dfa1169a4a3b3d38ccb9f4e74`、コード差分 `8cbb3ed6fa0c21473944c054bb88479fed746b97`。
- 環境: Windows x86_64（build 26300）、Rust 1.99.1 MSVC、mise 2026.11.2。特記がなければ指定 Orca worktree のルート。
- `verify-full` だけは [短パス検証](sv28-ruviform-pin-4ad7e1e1-short-path.md) も実施。通常環境の exit 1 は `os error 206` による InfrastructureFailure とし、検証本体は `NotRun`。

| # | コマンド | Exit | 結果 | 実測・制約 |
| --- | --- | ---: | --- | --- |
| 1 | `mise run sync-ui-deps` | 0 | Pass | vendor を target SHA に同期 |
| 2 | `mise run check-ruviform-rev` | 0 | Pass | lock sources 36、lockfile-primary、REV と再ビルドした frontend manifest を照合 |
| 3 | `mise run verify-full` | 1 | NotRun（InfrastructureFailure） | 指定 Orca root は `cargo fmt --all -- --check` 起動時 `os error 206` |
| 3 再実行 | `mise run verify-full` | 0 | Pass（短パスのみ） | `G:/sv28pin4ad`、同一 base/同一差分。fmt/check/lint/test 完走。3,705 passed / 0 failed / 48 ignored。ignored に Pass を割り当てない |
| 4 | `mise run test-rt` | 0 | Pass | `rt_` filter: 179 passed / 0 failed / 10 ignored。ignored は RT 実走件数に含めない |
| 5 | `mise run check-headless-deps` | 0 | Pass | 12 crates に禁止 GUI 依存なし |
| 6 | `mise run test-tim04-real-abi` | 0 | Pass | fixture build、8 passed / 0 failed / 0 ignored |
| 7 | `mise run test-tim04-l1` | 0 | Pass | fixture・runner build、4 passed / 0 failed / 0 ignored、protocol mismatch なし |
| 8 | `mise run test-tim03-l1` | 0 | Pass | out-of-process PCM: 2 passed / 0 failed / 0 ignored |
| 9 | `mise run test-pc-c4-l1` | 0 | Pass | static binding、typed reject、RT contract 各 2 passed / 0 failed / 0 ignored |
| 10 | `mise run check-ui` | 0 | Pass | vendor 照合と TypeScript 型チェック |
| 11 | `mise run test-ui` | 0 | Pass | 8 suites、73 tests |
| 12 | `mise run build-ui` | 0 | Pass | frontend manifest を含む生成物 |
| 13 | `mise run check-app-native` | 0 | Pass | `native` feature 型チェック |
| 14 | `mise run lint-app-native` | 0 | Pass | `native` feature、clippy `-D warnings` |
| 15 | `mise run build-app-native` | 0 | Pass | `synvelis-native` binary |
| 16 | `mise run check-app-gpui` | 0 | Pass | `gpui-test` feature 型チェック |
| 17 | `mise run lint-app-gpui` | 0 | Pass | `gpui-test` feature、clippy `-D warnings` |
| 18 | `mise run test-app-gpui` | 0 | Pass | 529 passed / 0 failed / 30 ignored。GPUI simulated scenario を実行。実 GUI と ignored は実走結果に含めない |
| 19 | `mise run lint-recording-real-input` | 0 | Pass | `real-device` feature の `--all-targets` lint。実入力なし |

TIM-04 の JSONL は、正規コマンドに `SYNVELIS_TIM04_REAL_ABI_EVIDENCE_DIR` / `SYNVELIS_TIM04_L1_EVIDENCE_DIR` を設定して取得した。`sv28-ruviform-pin-4ad7e1e1-tim04-real-abi/` と `sv28-ruviform-pin-4ad7e1e1-tim04-l1/` に、ABI、artifact SHA-256、対象 revision と既存 state/PCM oracle の結果を記録した。wire v13 の既存経路の非回帰であり、snapshot API の製品採用や capture quality の変更は判定していない。

## pstack Verification

- Runtime Verification: 19/19 Pass（うち `verify-full` は短パス再実行のみ）。実 ABI の artifact と runner を同一 locked graph で用いた。修正前後の TIM-03 と短パス再実行の記録は [ログ抜粋](sv28-ruviform-pin-4ad7e1e1-runtime-excerpts.txt) を参照。
- Formal Verification: `NotRun`。形式的保証や proof harness の変更なし。上流 formal lane の証跡を転用しない。
- 実 GUI・実 OS endpoint・物理 device・manual workflow: `NotRun`。GPUI simulated と feature lint では実行環境が異なる。必要な GUI-L2/EXT-L3 は製品 owner（SV#114/#115/#117/#126/#127/#176）が別途判定する。
- 統合 CI、macOS/Linux OS-L1、consumer-verify exact candidate、cross-consumer tuple: `NotRun`（Coordinator 側の後続 gate）。他 consumer の証拠を転用しない。
- Dynamic re-enumeration と capability-aware binding は rf#1090 の追従、capture quality は SV#128 の後続作業。docs index は Coordinator が統合時に整備する。

## 採否

ローカルでは採用候補。lockfile の変更は Ruviform の source に限定され、既存 oracle の更新は fixture 件数の 2 定数に収まった。必須 lane は承認された短パス再実行を含めて全て終了した。ローカルの結果を merge 後の統合受入には転用しない。[切り戻し](sv28-ruviform-pin-4ad7e1e1-rollback.md) は `NotRun`（ローカル採用判定のため不要）。
