# validation summary — ruviform `f4d1334e`

- OS/Arch: Windows x86_64（`x86_64-pc-windows-msvc`）
- target ruviform SHA: `f4d1334ef22af7b9781b27166c763512e8b1f44c`
- integrated synvelis main: `ba8d0984ff0d36d75fc289816c8944ae6d05a7e2`（最終確認でも `git fetch` 後の `origin/main` と `git ls-remote origin refs/heads/main` が一致）
- 検証方法: 長い Orca worktree path ではなく、実体 directory `G:\sv28pinf4d` の short-path git worktree（detached HEAD、同一 base、同一 uncommitted pin 差分）で実行。junction/subst ではないため cargo metadata canonical path も短く、Windows `os error 206` を回避した。
- ローカル検証であり、merge 後対象 SHA の 3OS CI / consumer-verify tuple ではない。
- frontend manifest host / vendor REV / Cargo.lock resolved SHA: いずれも `f4d1334ef22af7b9781b27166c763512e8b1f44c`（36 lockfile sources、REV match）

## Windows 長パス環境要因の切り分け

Orca worktree 本体で実行した初回 `mise run verify-full` は `cargo fmt --all -- --check` 起動直後に `ファイル名または拡張子が長すぎます。 (os error 206)` で exit 1 だった。fmt/check/test 本体は開始していない。証拠は `sv28-ruviform-pin-f4d1334e-verify-full-orca-path-os-error-206.txt`。前回 slice と同じ既知の Windows path length 環境要因と判断し、pin 差分を再現した short-path root で canonical lane を実行した。

## verify-full 本体完了証拠

short-path root の `mise run verify-full` は exit 0。log には `[fmt-check]`、`[check-full]`、`[lint-full]`、`[test-full]` の開始 marker が順に記録され、Doc-tests まで完了した。本体未開始の InfrastructureFailure ではない。抜粋は `sv28-ruviform-pin-f4d1334e-lane-04-verify-full-excerpt.txt`、lane 実行記録は `sv28-ruviform-pin-f4d1334e-canonical-validation.tsv`。

## canonical lanes

| # | canonical command | exit | verdict | 記録 |
| --- | --- | ---: | --- | --- |
| 1 | `mise run sync-ui-deps` | 0 | Pass | vendor を target SHA へ再生成 |
| 2 | `mise run check-ruviform-rev` | 0 | Pass | lock/vendor/frontend manifest 整合 |
| 3 | `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor` | 0 | Pass | vendor REV 必須モード |
| 4 | `mise run verify-full` | 0 | Pass | fmt/check/clippy/test 本体が開始・完了 |
| 5 | `mise run test-rt` | 0 | Pass | RT filter lane 完走、179 passed / 0 failed / 10 ignored |
| 6 | `mise run check-headless-deps` | 0 | Pass | GUI/GPU/WebView 混入なし |
| 7 | `SYNVELIS_TIM04_REAL_ABI_EVIDENCE_DIR=G:/orca/workspaces/synvelis/sv28-pin-f4d1334e/evidence/sv28/sv28-ruviform-pin-f4d1334e-tim04-real-abi mise run test-tim04-real-abi` | 0 | Pass | 8 passed / 0 failed / 0 ignored。fixture 実走 |
| 8 | `SYNVELIS_TIM04_L1_EVIDENCE_DIR=G:/orca/workspaces/synvelis/sv28-pin-f4d1334e/evidence/sv28/sv28-ruviform-pin-f4d1334e-tim04-l1 mise run test-tim04-l1` | 0 | Pass | 4 passed / 0 failed / 0 ignored。runner/fixture 実走 |
| 9 | `mise run test-tim03-l1` | 0 | Pass | 2 passed / 0 failed |
| 10 | `mise run test-pc-c4-l1` | 0 | Pass | real ABI binding / typed rejects / RT contract の 3 suite それぞれ 2 passed / 0 failed。readonly 製品証拠化の意味には読み替えない |
| 11 | `mise run check-ui` | 0 | Pass | frontend typecheck/vendor 照合 |
| 12 | `mise run test-ui` | 0 | Pass | 8 files / 73 tests passed |
| 13 | `mise run build-ui` | 0 | Pass | dist manifest 再生成、host target 一致 |
| 14 | `mise run check-app-native` | 0 | Pass | native feature typecheck |
| 15 | `mise run lint-app-native` | 0 | Pass | native feature clippy |
| 16 | `mise run build-app-native` | 0 | Pass | native binary build |
| 17 | `mise run check-app-gpui` | 0 | Pass | gpui-test feature typecheck |
| 18 | `mise run lint-app-gpui` | 0 | Pass | gpui-test feature clippy |
| 19 | `mise run test-app-gpui` | 0 | Pass | GPUI-simulated tests 529 passed / 0 failed / 30 ignored。実 GUI/pixel evidence ではない |
| 20 | `mise run lint-recording-real-input` | 0 | Pass | compile/lint のみ。実 device test ではない |
| 21 | `mise exec -- prek run --all-files` | 0 | Pass | 全衛生 hook pass。初回は validation worktree で lane 再生成された `evidence/sv101` JSON の EOF を hook が修正して exit 1、修正済み tree で再実行して exit 0 |

skip/env missing を Pass にしていない。TIM-04 lane は dedicated mise task が fixture/runner を build し、artifact-dependent test を実行した。21 lane の個別 log/excerpt は `sv28-ruviform-pin-f4d1334e-lane-*.txt` に保存した。

## TIM-04 artifact evidence

- real ABI JSONL: 53 files、verdict counts `{'Pass': 51, 'Unsupported': 2}`。2件の `Unsupported` は typed runtime endpoint capability で本受入対象外。
- L1 JSONL: 1 file / 52 cases、verdict counts `{'Pass': 52}`。
- permission/state matrix は `sv28-ruviform-pin-f4d1334e-tim04-permission-state-matrix.md`。VST3/CLAP 両形式で unarmed capability、permission trigger `8.5/9.0`、disarm recovery、triggerless roundtrip、malformed-state non-PermissionDenied を Pass。
- mock/in-process `tim04_plugin_state` は verify-full 内で 12 passed / 0 failed。
- wire v12: runner/fixture/host が同一 locked graph から build され、protocol mismatch は観測されなかった。`QueryProvenance` の consumer 採用証拠ではない。

## rf#1089 read-only fixture impact

`test_gain` は upstream で `Gain` id 0 に加えて `ReadOnlyMeter` id 1 を公開する。Synvelis の現行 production composition は static `ParamInfo` catalog を明示し、host enumeration から自動 authority 化しないため、PC-C4 lane の pass は現行 static catalog に対する非回帰である。rf#1089 前の「test_gain に read-only parameter がない」という typed-reject evidence を、pin 後も upstream fixture surface の記述として扱ってはならない。readonly typed reject の real-fixture 製品証拠化、catalog authority、dynamic re-enumeration は sv#101/#122 に残す。詳細は `sv28-ruviform-pin-f4d1334e-fixture-impact.md`。

## 採用しない upstream seam の正直な分類

- rf#1071 provenance/offline attestation: `QueryProvenance` / `attach_with_offline_attestation` は Synvelis で未接続。通常 attach の `OfflineRenderSupport::Unknown` 維持を workspace regression で確認。real ABI `Verified` harness は NotRun/後続。
- rf#1072 coordinated capture: token/capability は未接続。`CaptureMode::Coordinated` は request vocabulary であり observed quality の実測主張ではない。Created boundary contract docs も positive real ABI evidence の scope を Initialized/Activated へ広げない。
- rf#1009 xrun diagnostics: provisioned endpoint、xrun regression acceptance、regression count zero の証拠へ転用しない。
- rf#1090 ParameterSnapshot/re-enumeration: additive vocabulary/contract のみ。dynamic post-attach re-enumeration の consumer implementation ではない。
- rf#281 / consumer-verify exact tuple / AudioLens pin: この slice では NotRun。Coordinator 側 gate に残す。

## pstack Verification

- Runtime Verification: Pass。21/21 canonical lanes が Windows x86_64 short-path worktreeで exit 0。artifact-dependent TIM-04 lane も fixture/runner build込みで実行し、skip/env missing を Pass にしていない。
- Formal Verification: NotRun / NotApplicable。dependency pin と consumer evidence 再検証 slice であり、新規の formal model/proof obligation や proof-producing implementation change はない。rf#1071/rf#1072/rf#1090 の additive seam は未採用であり、upstream/consumer verification evidence を formal proof へ読み替えていない。
- pstack session subagent review: NotRun。Coordinator 指定の direct session で作業し、subagent/helper worker review は使用しなかった。

## rollback / CI 境界

- rollback memo: `sv28-ruviform-pin-f4d1334e-rollback.md`。21/21 canonical lanes が exit 0 で rollback は NotRun。
- この summary は local canonical validation。post-merge CI evidence とは区別し、CI結果を事前に成功として扱わない。
