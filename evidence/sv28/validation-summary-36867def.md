# validation summary — ruviform `36867def`

- OS/Arch: Windows x86_64（`x86_64-pc-windows-msvc`）
- target ruviform SHA: `36867defc8db395768ddf397bfe746466dcb8542`
- integrated synvelis main: `3cf745e0605e8cd25826f28a04dad51f75cf37b0`（fetch 再確認時点で移動なし）
- 検証方法: 長い Orca worktree path ではなく、実体 directory `G:\sv28pin36867` の short-path git worktree（detached HEAD、同一 base）で実行。junction/subst ではないため cargo metadata canonical path も短く、Windows `os error 206` を回避した。
- ローカル検証であり、merge 後対象 SHA の 3OS CI / consumer-verify tuple ではない。
- frontend dist manifest host: `36867defc8db395768ddf397bfe746466dcb8542`

## verify-full 本体完了証拠

`mise run verify-full` は exit 0。log には `[fmt-check]`、`[check-full]`、`[lint-full]`、`[test-full]` の開始 marker が順に記録され、Doc-tests まで完了した。本体未開始の InfrastructureFailure ではない。抜粋は `evidence/sv28/verify-full-short-path-excerpt-36867def.txt`、lane 実行記録は `evidence/sv28/canonical-validation-36867def.tsv`。

## canonical lanes

| # | canonical command | exit | verdict | 記録 |
| --- | --- | ---: | --- | --- |
| 1 | `mise run sync-ui-deps` | 0 | Pass | vendor を target SHA へ再生成 |
| 2 | `mise run check-ruviform-rev` | 0 | Pass | lock/vendor/frontend manifest 整合 |
| 3 | `mise exec -- node tools/check-ruviform-rev.mjs --require-vendor` | 0 | Pass | vendor REV 必須モード |
| 4 | `mise run verify-full` | 0 | Pass | fmt/check/clippy/test 本体が開始・完了 |
| 5 | `mise run test-rt` | 0 | Pass | RT filter lane 完走 |
| 6 | `mise run check-headless-deps` | 0 | Pass | GUI/GPU/WebView 混入なし |
| 7 | `SYNVELIS_TIM04_REAL_ABI_EVIDENCE_DIR=G:/orca/workspaces/synvelis/sv28-pin-36867/evidence/sv28/tim04-real-abi-36867def mise run test-tim04-real-abi` | 0 | Pass | 8 passed / 0 failed / 0 ignored。fixture 実走 |
| 8 | `SYNVELIS_TIM04_L1_EVIDENCE_DIR=G:/orca/workspaces/synvelis/sv28-pin-36867/evidence/sv28/tim04-l1-36867def mise run test-tim04-l1` | 0 | Pass | 4 passed / 0 failed / 0 ignored。runner/fixture 実走 |
| 9 | `mise run test-tim03-l1` | 0 | Pass | 2 passed / 0 failed |
| 10 | `mise run test-pc-c4-l1` | 0 | Pass | typed rejects/RT contract pass。tracked sv101 evidence を target SHA で再生成 |
| 11 | `mise run check-ui` | 0 | Pass | frontend typecheck/vendor 照合 |
| 12 | `mise run test-ui` | 0 | Pass | 8 files / 73 tests passed |
| 13 | `mise run build-ui` | 0 | Pass | dist manifest 再生成、host target一致 |
| 14 | `mise run check-app-native` | 0 | Pass | native feature typecheck |
| 15 | `mise run lint-app-native` | 0 | Pass | native feature clippy |
| 16 | `mise run build-app-native` | 0 | Pass | native binary build |
| 17 | `mise run check-app-gpui` | 0 | Pass | gpui-test feature typecheck |
| 18 | `mise run lint-app-gpui` | 0 | Pass | gpui-test feature clippy |
| 19 | `mise run test-app-gpui` | 0 | Pass | GPUI-simulated tests 525 passed / 0 failed / 28 ignored。実 GUI/pixel evidence ではない |
| 20 | `mise run lint-recording-real-input` | 0 | Pass | compile/lint のみ。実 device test ではない |
| 21 | `mise exec -- prek run --all-files` | 0 | Pass | 全衛生 hook pass |

skip/env missing を Pass にしていない。TIM-04 lane は dedicated mise task が fixture/runner を build し、artifact-dependent test を実行した。

## TIM-04 artifact evidence

- real ABI JSONL: 53 files、verdict counts `{'Pass': 51, 'Unsupported': 2}`。2件の `Unsupported` は typed runtime endpoint capability で本受入対象外。
- L1 JSONL: 1 file、verdict counts `{'Pass': 52}`。
- permission/state matrix は `evidence/sv28/tim04-permission-state-matrix-36867def.md`。VST3/CLAP 両形式で unarmed capability、permission trigger `8.5/9.0`、disarm recovery、triggerless roundtrip、malformed-state non-PermissionDenied を Pass。
- mock/in-process `tim04_plugin_state` は verify-full 内で 12 passed / 0 failed。

## 採用しない upstream seam の正直な分類

- rf#1071: `attach_with_offline_attestation` は Synvelis で未接続。通常 attach の `OfflineRenderSupport::Unknown` 維持を workspace regression で確認。real ABI `Verified` harness は NotRun/後続。
- rf#1072: coordinated capture token/capability は未接続。`CaptureMode::Coordinated` は request vocabulary であり observed quality の実測主張ではない。

## pstack Verification

- Runtime Verification: Pass。21/21 canonical lanes が Windows x86_64 short-path worktreeで exit 0。artifact-dependent TIM-04 lane も fixture/runner build込みで実行し、skip/env missing を Pass にしていない。
- Formal Verification: NotRun / NotApplicable。dependency pin と consumer evidence 再検証 slice であり、新規の formal model/proof obligation や proof-producing implementation change はない。rf#1071/rf#1072 の additive seam は未採用であり、upstream/consumer verification evidence を formal proof へ読み替えていない。
- pstack session subagent review: NotRun。Coordinator 指定の direct session で作業し、subagent/helper worker review は使用しなかった。

## rollback / CI 境界

- rollback memo: `rollback-36867def.md`。21/21 canonical lanes が exit 0 で rollback は NotRun。
- この summary は local canonical validation。post-merge CI evidence とは区別し、CI結果を事前に成功として扱わない。
