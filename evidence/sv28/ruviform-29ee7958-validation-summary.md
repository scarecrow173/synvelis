# sv28 ruviform pin 29ee7958 validation summary

- 記録日: 2026-12-04（JST）
- branch: `chore/28-ruviform-pin-current`
- synvelis base: `bc61c936829b17678a24ac96cf26ae07f0c0001e`
- before ruviform rev: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`
- candidate/target ruviform rev: `29ee79587b4c80327e7a6532722a7a519a976c52`
- OS/Arch: Windows x86_64（`x86_64-pc-windows-msvc`）
- toolchain: rust `1.99.1`（mise 管理）
- 実行 root: `G:\sv28pin29ee`（short-path validation root。base `bc61c936` + 同じ `Cargo.lock` pin 差分）

## Windows 長パス起因の環境失敗と扱い

Orca worktree パスで最初に実行した `mise run verify-full` は、`cargo fmt` 本体の開始前に `ファイル名または拡張子が長すぎます。 (os error 206)` で失敗した。テスト失敗や upstream regression ではないため、pin slice では短い validation root `G:\sv28pin29ee` を detached worktree として作成し、同じ base と同じ lockfile 差分を適用して canonical lane を実行した。失敗出力は `ruviform-29ee7958-verify-full-orca-path-os-error-206.txt` に残す。

## canonical lane 結果

| lane | 実行コマンド | exit | 結果 / 要点 |
| --- | --- | ---: | --- |
| sync-ui-deps | `mise run sync-ui-deps` | 0 | Pass。`ruviform ui/* already synced @ 29ee79587b` |
| check-ruviform-rev | `mise run check-ruviform-rev` | 0 | Pass。`resolved 29ee79587b4c80327e7a6532722a7a519a976c52 (36 lockfile sources, lockfile-primary, REV match)` |
| verify-full | `mise run verify-full` | 0 | Pass。fmt/check/lint/test すべて成功。workspace test 集計は 393 suite、3922 passed / 0 failed / 68 ignored |
| test-rt | `mise run test-rt` | 0 | Pass。rt_ filter で 187 passed / 0 failed / 14 ignored |
| check-headless-deps | `mise run check-headless-deps` | 0 | Pass。`no GUI framework deps in 12 headless crates` |
| test-tim03-l1 | `mise run test-tim03-l1` | 0 | Pass。CLAP/VST3 の 2 test が pass。両 format で scan/lifecycle/attach/detach/defined output membership/delivery budget oracle が pass |
| check-ui | `mise run check-ui` | 0 | Pass。vendor sync check + `tsc --noEmit` |
| test-ui | `mise run test-ui` | 0 | Pass。vitest 8 files / 73 tests passed |
| build-ui | `mise run build-ui` | 0 | Pass。vite build 成功、manifest `synvelis-assets.json` を生成 |
| check-app-native | `mise run check-app-native` | 0 | Pass |
| lint-app-native | `mise run lint-app-native` | 0 | Pass |
| build-app-native | `mise run build-app-native` | 0 | Pass。`synvelis-native` binary build 成功 |
| check-app-gpui | `mise run check-app-gpui` | 0 | Pass |
| lint-app-gpui | `mise run lint-app-gpui` | 0 | Pass |
| test-app-gpui | `mise run test-app-gpui` | 0 | Pass。573 passed / 0 failed / 47 ignored |
| lint-recording-real-input | `mise run lint-recording-real-input` | 0 | Pass。real-device feature compile/lint surface。実 device 実行ではない |
| prek hygiene | `mise exec -- prek run --all-files` | 0 | Pass。trailing whitespace/end-of-file/YAML/TOML/line-ending/BOM/private-key/actionlint hook がすべて pass |

`verify-full` の内訳は、`fmt-check` = `cargo fmt --all -- --check`、`check-full` = `cargo check --workspace --all-targets --locked`、`lint-full` = `cargo clippy --workspace --all-targets --locked -- -D warnings`、`test-full` = `cargo test --workspace --locked`。いずれも exit 0。

生ログは local validation artifact として取得したが、repository hygiene 上の ignore 規則に従い commit 対象にはしない。本ファイルと lane status / measurements にコマンド出力の要点と exit code を記録する。mbx が cache mapping / UTF-8 build-script warning と `proc-macro-error2` の future-incompat report を出したが、いずれも exit 0 を妨げる lint/test failure ではなかった。原因不明の警告を抑制する変更はしていない。

## L1 artifact oracle の要点

`test-tim03-l1` では、runner は `SYNVELIS_TIM03_L1_CLAP_RUNNER` / `SYNVELIS_TIM03_L1_VST3_RUNNER` 経路で解決され、host route は `L1 OutOfProcessSpec` だった。CLAP artifact hash は `852f602a903679db88909fd7123dcc3bf523b27cb6d198f55272c8b703b48533`、VST3 artifact hash は `838ff24c6d4973d1411b8db37d09db044f79893cb71578b7af1df7ad39c83d09`。両方で `delivered_matched_blocks=15`、`dropped_submit_deltas=0`、`substituted_blocks=7`、`latency_frames=1024`。precision claim は upstream oracle どおり `not exact — lookahead/substitution-capable L1 pipeline`。crash/hang fault isolation と tempo/loop automation sample accuracy は lane の定義どおり NotRun。

## 採否判断

採用。lockfile 差分は 36 ruviform source fragment の SHA 置換だけで scoped であり、task spec の 36 fixture はすべて既に `Option<&[BusDescriptor]>` シグネチャだったため source 適応は不要だった。必須 canonical lane と prek hygiene はすべて exit 0 だった。

## 実行しない gate

| gate | 状態 | 理由 / 後続 |
| --- | --- | --- |
| `mise run test-recording-real-input` | NotRun | 実 audio device 必須。本 slice では compile/lint surface のみ |
| `mise run test-recording-virtual-endpoint` | NotRun | provisioned endpoint 環境と consumer workflow が未整備。環境不在時の exit 0 を Pass にしない |
| synvelis#115 Slice B / SysVAD consumer workflow | Deferred | upstream primitive の製品採用とは別 slice |
| 実 GUI、実 OS Window、実 Plugin Editor/Native Dock、物理 Audio/MIDI 機材、市販 plugin | NotRun | 本 slice の必須検証に含めない |
| ruviform #219/#294、AudioLens #127 cross-consumer tuple | NotRun | 後続 slice |
| merge 後 main SHA の 3OS CI / Daily Full CI | NotRun | Coordinator が統合検証として確認 |
| Windows GUI-L2/EXT-L3 owner 別証拠 | NotRun | 後続 slice。本 slice の L1/local Pass と混同しない |

## rollback

rollback は NotRun（採用のため不要）。手順は `ruviform-29ee7958-rollback.md` に記録した。post-merge CI 失敗時は force push/history rewrite をせず、revert PR または rollback PR で対応する。
