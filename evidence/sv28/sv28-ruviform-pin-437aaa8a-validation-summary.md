# validation summary — ruviform `437aaa8a`

- OS/Arch: Windows x86_64（`x86_64-pc-windows-msvc`）
- target ruviform SHA: `437aaa8ab81a23c92915573dcd56c50fbb817899`
- 分類: rf#1200 scheduled-control contract implementation を含む feature-bearing bump。cadence-keeping/no-op ではない。Synvelis は新 API を locked graph で利用可能にするが、本 slice では consumer adoption / TIM-03 S1 を実装しない
- synvelis dispatch base: `76656f134f83e358da5c645fb9c4bac856392c62`
- integrated synvelis main: `6dd97f39bf36e8229d048383cd259389568aa763`。canonical lane はこの最終 HEAD で実行した
- post-target drift: 最終確認時点でも ruviform upstream main は fixed target `437aaa8ab81a23c92915573dcd56c50fbb817899` と一致し、post-target drift はなかった
- 検証方法: `verify-full` だけは Windows path canonicalization の os error 206 を回避するため検証専用 short-path mirror worktree `G:\sv28v437` で実行した。残り 18 canonical lanes は Dispatch worktree `G:\orca\workspaces\synvelis\sv28-pin-437aaa8a` で実行した
- ローカル検証であり、merge 後対象 SHA の 3OS CI / consumer-verify tuple ではない
- frontend manifest host / vendor REV / Cargo.lock resolved SHA: いずれも `437aaa8ab81a23c92915573dcd56c50fbb817899`（36 lockfile sources、REV match）

## Windows 長パス環境要因の切り分け

Dispatch worktree本体で実行した `mise run verify-full` は `cargo fmt --all -- --check` 起動直後に `ファイル名または拡張子が長すぎます。 (os error 206)` で exit 1 だった。fmt/check/test 本体は開始していない。証拠は `sv28-ruviform-pin-437aaa8a-verify-full-orca-path-os-error-206.txt`。今回は junction 検証を再実行せず、前回 pin `543dced7` の precedent と本 run の os error 206 log に基づいて InfrastructureFailure と分類した。`G:/sv28v437` は junction/subst ではなく独立した short-path git worktreeで、同一 HEAD・同一 Cargo.lock diff を照合した。詳細は `sv28-ruviform-pin-437aaa8a-short-path.md`。

## verify-full 本体完了証拠

short-path mirror の `mise run verify-full` は exit 0。log には `[fmt-check]`、`[check-full]`、`[lint-full]`、`[test-full]` の開始 marker が順に記録され、Doc-tests まで完了した。本体未開始の InfrastructureFailure ではない。cargo test 集計は 4,015 passed / 0 failed / 69 ignored（複数 crate/test binary の合計）。artifact-dependent real ABI test は verify-full 内では明示 ignored だが、dedicated lane 06/07 で fixture/runner build込みに実行した。

## canonical lanes

| # | canonical command | exit | verdict | 記録 |
| --- | --- | ---: | --- | --- |
| 01 | `mise run sync-ui-deps` | 0 | Pass | vendor を target SHA へ再生成 |
| 12 | `mise run build-ui` | 0 | Pass | frontend dist/manifest 再生成、host target 一致 |
| 02 | `mise run check-ruviform-rev` | 0 | Pass | lock/vendor/frontend manifest 整合、36 sources / REV match |
| 03 | `mise run verify-full` | 0 | Pass | fmt/check/clippy/test 本体が開始・完了。4,015 passed / 0 failed / 69 ignored |
| 04 | `mise run test-rt` | 0 | Pass | RT filter lane 完走、193 passed / 0 failed / 14 ignored |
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
| 18 | `mise run test-app-gpui` | 0 | Pass | GPUI-simulated tests 591 passed / 0 failed / 47 ignored。実 GUI/pixel evidence ではない |
| 19 | `mise run lint-recording-real-input` | 0 | Pass | `real-device` feature compile/lint のみ。実 device test ではない |

skip/env missing を Pass にしていない。TIM-04 lane は dedicated mise task が fixture/runner を build し、artifact-dependent test を実行した。19 lane の個別 log は `sv28-ruviform-pin-437aaa8a-lane-*.txt`、command/exit code の表は `sv28-ruviform-pin-437aaa8a-canonical-validation.tsv` に保存した。補助確認として `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor` も exit 0（`sv28-ruviform-pin-437aaa8a-lane-20-supplemental-require-vendor.txt`）。

## TIM-04 artifact evidence

- real ABI JSONL: 68 files / 68 rows、verdict counts `Pass: 54` / `Unsupported: 14`。
- L1 JSONL: 2 files / 92 rows、verdict counts `Pass: 80` / `Unsupported: 12`。
- real ABI Unsupported の 12件と L1 Unsupported の 12件は state capture quality / blob oracle matrix、real ABI 2件は typed runtime endpoint capability。本 slice の acceptance 対象外であり、Pass へ読み替えない。
- permission/state matrix は `sv28-ruviform-pin-437aaa8a-tim04-permission-state-matrix.md`。VST3/CLAP 両形式で unarmed capability、permission trigger `8.5/9.0`、disarm recovery、triggerless roundtrip、malformed-state non-PermissionDenied を Pass。
- mock/in-process `tim04_plugin_state` state contract suite は verify-full 内で実行された。artifact-dependent real ABI tests が verify-full 内で ignored でも、dedicated lane で実走済み。
- wire protocol/fixture contract の range 内 diff はなく、runner/fixture/host が同一 locked graph から build された。protocol mismatch は観測されなかった。

## adapter fix 判定

公開 `pub` item の削除が upstream diff で確認されなかったことに加え、`verify-full` の workspace fmt/check/clippy/test、`lint-recording-real-input` の `real-device` feature clippy、native/gpui/UI/TIM lanes がすべて exit 0 だった。したがって consumer adapter fix は不要だった。rf#1200 の additive API と compile-neutral 根拠は hypothesis として扱い、lane 実測で adapter fix 不要を確認した。scheduled-control API の consumer adoption は行っていない。

## 採用しない upstream seam の正直な分類

- rf#1200 scheduled-control contract API: locked graph で利用可能になったが、`schedule_control_group` / `request_scheduled` / `install_plan_scheduled` / `stage_scheduled_group` を呼ぶ production seam、TIM-03 S1/S2/S3、consumer oracle は実装していない。
- upstream `tests/scheduled_control.rs` / rf#1200 upstream evidence: API/behavior diff review の入力として参照したが、Synvelis consumer Pass へ転用していない。
- correlation token echo、atomic group、fail-closed late rejection: upstream contract として分類したが、本 slice の consumer behavior 採用ではない。既存 legacy behavior の非回帰は既存 laneで確認した。
- 実 GUI/実 device/provisioned endpoint acceptance、cross-consumer exact tuple、consumer-verify exact run、AudioLens pin: この slice では NotRun。Coordinator/後続 gate に残す。

## pstack Verification

- Runtime Verification: Pass。19/19 canonical lanes の exit code を個別 log と TSV に記録した。artifact-dependent TIM-04 lane も fixture/runner build込みで実行し、skip/env missing を Pass にしていない。
- Formal Verification: NotRun / NotApplicable。dependency pin と consumer evidence 再検証 slice であり、新規の formal model/proof obligation や proof-producing implementation change はない。upstream additive seam は未採用であり、verification evidence を formal proof へ読み替えていない。
- pstack session subagent review: NotRun。Coordinator 指定の direct session で作業し、subagent/helper worker review は使用しなかった。

## rollback / CI 境界

- rollback memo: `sv28-ruviform-pin-437aaa8a-rollback.md`。19/19 canonical lanes が exit 0 で rollback は NotRun。
- この summary は local canonical validation。post-merge CI evidence とは区別し、CI結果を事前に成功として扱わない。
- pre-commit hooks all-files: Pass。`mise exec -- prek run --all-files` は最終 staged tree に対して exit 0（`sv28-ruviform-pin-437aaa8a-lane-21-prek-all-files-final.txt`）。
