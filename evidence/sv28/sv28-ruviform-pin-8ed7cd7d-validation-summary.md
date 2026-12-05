# validation summary — ruviform `8ed7cd7d`

- OS/Arch: Windows x86_64（`x86_64-pc-windows-msvc`）
- target ruviform SHA: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- integrated synvelis main: `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`（PR 作成前の最終確認でも `git fetch` 後の `origin/main` と `git ls-remote origin refs/heads/main` が一致）
- post-target drift: ruviform upstream main は最終確認時点で `46d2d1a646c73548bc8d131032f49d00cabd91b7` へ進んでいた。`8ed7cd7d..46d2d1a6` は rf#281 consumer-verify workflow/contract test/docs/evidence 1 commit で `crates/` source 差分 0 のため、Coordinator 確認のうえ fixed target `8ed7cd7d` のまま検証・PR化する。次回 pin bump で `46d2d1a6` 以降を target にする
- 検証方法: 長い Orca worktree path ではなく、実体 directory `G:\sv28pin8e` の short-path git worktree（detached HEAD、同一 base、同一 uncommitted pin 差分）で実行。junction/subst ではないため cargo metadata canonical path も短く、Windows `os error 206` を回避した。
- ローカル検証であり、merge 後対象 SHA の 3OS CI / consumer-verify tuple ではない。
- frontend manifest host / vendor REV / Cargo.lock resolved SHA: いずれも `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`（36 lockfile sources、REV match）

## Windows 長パス環境要因の切り分け

Orca worktree 本体で実行した初回 `mise run verify-full` は `cargo fmt --all -- --check` 起動直後に `ファイル名または拡張子が長すぎます。 (os error 206)` で exit 1 だった。fmt/check/test 本体は開始していない。証拠は `sv28-ruviform-pin-8ed7cd7d-verify-full-orca-path-os-error-206.txt`。前回 slice と同じ既知の Windows path length 環境要因と判断し、pin 差分を再現した short-path root で canonical lane を実行した。

## verify-full 本体完了証拠

short-path root の `mise run verify-full` は exit 0。log には `[fmt-check]`、`[check-full]`、`[lint-full]`、`[test-full]` の開始 marker が順に記録され、Doc-tests まで完了した。本体未開始の InfrastructureFailure ではない。cargo test 集計は 3,960 passed / 0 failed / 69 ignored（複数 crate/test binary の合計）。artifact-dependent real ABI test は verify-full 内では明示 ignored だが、dedicated lane 06/07 で fixture/runner build込みに実行した。

## canonical lanes

| # | canonical command | exit | verdict | 記録 |
| --- | --- | ---: | --- | --- |
| 01 | `mise run sync-ui-deps` | 0 | Pass | vendor を target SHA へ再生成 |
| 12 | `mise run build-ui` | 0 | Pass | frontend dist/manifest 再生成、host target 一致 |
| 02 | `mise run check-ruviform-rev` | 0 | Pass | lock/vendor/frontend manifest 整合、36 sources / REV match |
| 03 | `mise run verify-full` | 0 | Pass | fmt/check/clippy/test 本体が開始・完了。3,960 passed / 0 failed / 69 ignored |
| 04 | `mise run test-rt` | 0 | Pass | RT filter lane 完走、192 passed / 0 failed / 14 ignored |
| 05 | `mise run check-headless-deps` | 0 | Pass | GUI/GPU/WebView 混入なし |
| 06 | `SYNVELIS_TIM04_REAL_ABI_EVIDENCE_DIR=... mise run test-tim04-real-abi` | 0 | Pass | 8 passed / 0 failed / 0 ignored。fixture cdylib build込み実走 |
| 07 | `SYNVELIS_TIM04_L1_EVIDENCE_DIR=... mise run test-tim04-l1` | 0 | Pass | 5 passed / 0 failed / 0 ignored。runner/fixture build込み実走 |
| 08 | `mise run test-tim03-l1` | 0 | Pass | 2 passed / 0 failed / 0 ignored |
| 09 | `mise run test-pc-c4-l1` | 0 | Pass | real ABI binding / typed rejects / RT contract の 3 suite 合計 6 passed / 0 failed / 0 ignored |
| 10 | `mise run check-ui` | 0 | Pass | vendor sync check + typecheck |
| 11 | `mise run test-ui` | 0 | Pass | 8 files / 73 tests passed |
| 13 | `mise run check-app-native` | 0 | Pass | native feature typecheck |
| 14 | `mise run lint-app-native` | 0 | Pass | native feature clippy |
| 15 | `mise run build-app-native` | 0 | Pass | native binary build |
| 16 | `mise run check-app-gpui` | 0 | Pass | gpui-test feature typecheck |
| 17 | `mise run lint-app-gpui` | 0 | Pass | gpui-test feature clippy |
| 18 | `mise run test-app-gpui` | 0 | Pass | GPUI-simulated tests 577 passed / 0 failed / 47 ignored。実 GUI/pixel evidence ではない |
| 19 | `mise run lint-recording-real-input` | 0 | Pass | `real-device` feature compile/lint のみ。実 device test ではない |

skip/env missing を Pass にしていない。TIM-04 lane は dedicated mise task が fixture/runner を build し、artifact-dependent test を実行した。19 lane の個別 log は `sv28-ruviform-pin-8ed7cd7d-lane-*.txt`、command/exit code の表は `sv28-ruviform-pin-8ed7cd7d-canonical-validation.tsv` に保存した。補助確認として `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor` も exit 0（`sv28-ruviform-pin-8ed7cd7d-supplemental-require-vendor.txt`）。

## TIM-04 artifact evidence

- real ABI JSONL: 68 files / 68 rows、verdict counts `Pass: 54` / `Unsupported: 14`。
- L1 JSONL: 2 files / 92 rows、verdict counts `Pass: 80` / `Unsupported: 12`。
- real ABI Unsupported の 12件と L1 Unsupported の 12件は state capture quality / blob oracle matrix、real ABI 2件は typed runtime endpoint capability。本 slice の acceptance 対象外であり、Pass へ読み替えない。
- permission/state matrix は `sv28-ruviform-pin-8ed7cd7d-tim04-permission-state-matrix.md`。VST3/CLAP 両形式で unarmed capability、permission trigger `8.5/9.0`、disarm recovery、triggerless roundtrip、malformed-state non-PermissionDenied を Pass。
- mock/in-process `tim04_plugin_state` state contract suite は verify-full 内で 12 passed / 0 failed。artifact-dependent real ABI tests が verify-full 内で ignored でも、dedicated lane で実走済み。
- wire protocol/fixture contract の range 内 diff はなく、runner/fixture/host が同一 locked graph から build された。protocol mismatch は観測されなかった。

## adapter fix 判定

公開 `pub` item の削除が upstream diff で確認されなかったことに加え、`verify-full` の workspace fmt/check/clippy/test、`lint-recording-real-input` の `real-device` feature clippy、native/gpui/UI/TIM lanes がすべて exit 0 だった。したがって consumer adapter fix は不要だった。`ruviform-audio-device` の fault trace/provenance、`ruviform-audio-test` の新規 oracle、`ruviform-io-wav` test-only oracle 接続は機能採用していない。

## 採用しない upstream seam の正直な分類

- ruviform-audio-test の PCM transfer/精度変換/endian repacking/float→integer/no-position provenance oracle: additive test vocabulary として記録するのみで、Synvelis 製品テストへ移植しない。
- `wasapi_input.rs` fault trace/provenance: production feature compile/lint の非回帰は確認したが、製品機能や state-capture quality 採用へ接続しない。
- rf#1118 virtual driver removal lifecycle: Synvelis endpoint acceptance、regression count zero、device removal recovery 完了の証拠へ転用しない。
- rf#1186 positive xrun injection Unsupported 再分類: upstream harness classification として記録し、Synvelis xrun acceptance や endpoint verdict へ転用しない。
- cross-consumer exact tuple、consumer-verify exact run、AudioLens pin、実 GUI/実 device/provisioned endpoint acceptance: この slice では NotRun。Coordinator/後続 gate に残す。

## pstack Verification

- Runtime Verification: Pass。19/19 canonical lanes が Windows x86_64 short-path worktreeで exit 0。artifact-dependent TIM-04 lane も fixture/runner build込みで実行し、skip/env missing を Pass にしていない。
- Formal Verification: NotRun / NotApplicable。dependency pin と consumer evidence 再検証 slice であり、新規の formal model/proof obligation や proof-producing implementation change はない。upstream additive seam は未採用であり、verification evidence を formal proof へ読み替えていない。
- pstack session subagent review: NotRun。Coordinator 指定の direct session で作業し、subagent/helper worker review は使用しなかった。

## rollback / CI 境界

- rollback memo: `sv28-ruviform-pin-8ed7cd7d-rollback.md`。19/19 canonical lanes が exit 0 で rollback は NotRun。
- この summary は local canonical validation。post-merge CI evidence とは区別し、CI結果を事前に成功として扱わない。
- pre-commit hooks all-files: Pass。`mise exec -- prek run --all-files` は staged final tree に対して exit 0（`sv28-ruviform-pin-8ed7cd7d-lane-21-prek-all-files-final.txt`）。
