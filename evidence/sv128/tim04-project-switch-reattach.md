# TIM-04 project-switch engine re-attach evidence (synvelis#128)

## 対象

- base: `f305ab2f`（最終検証前に取り込んだ origin/main）
- 検証 head: `5d6488a40342897ef15a51efdd202e6f2b549e7f`（evidence commit前）
- OS/Arch: Windows x86_64、Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- ruviform resolved rev: `437aaa8ab81a23c92915573dcd56c50fbb817899`（pin変更なし）

本 slice は re-attach infrastructure と typed receipt のみを主張する。plugin state restore-at-attach、state continuity、Exact/BitExact、real ABI、GUI/EXT-L3、Issue #128 全体 close は主張しない。

## Canonical lanes

| lane | verdict | evidence |
| --- | --- | --- |
| `mise run fmt-check` | InfrastructureFailure (dispatch worktree) / Pass (mirror) | dispatch worktreeでは `os error 206`。verification-only mirror `/c/sv128ra2` を `5d6488a` で作成し同一 HEAD で exit 0。mirrorは commitせず削除 |
| `mise run check synvelis-app` | Pass | exit 0 |
| `mise run lint synvelis-app` | Pass | exit 0 |
| `mise run test synvelis-app --test tim04_project_switch_reattach` | Pass | 6 passed / 0 failed |
| `mise run test synvelis-app --test pc_c4_webview_composition` | Pass | 3 passed / 0 failed |
| `mise run test synvelis-app --test sf03_session_engine` | Pass | 5 passed / 0 failed |
| `mise run test synvelis-app` | Pass | exit 0、集計 574 passed / 0 failed / 87 suites |
| `mise run test-rt` | Pass | exit 0 |
| `mise run check-headless-deps` | Pass | exit 0 |

comment-only commit `5d6488a` は code semanticsを変えない Rustdoc修正のみ。check/lint/test lanes は直前の同一 implementation semanticsで実行し、fmt-check は `5d6488a` そのもので mirror Passを確認した。cargo直接実行は補助証拠（canonical=mise）であり、fmtの補助確認に `cargo fmt -p synvelis-app -- --check` exit 0を実行した。

## Oracle evidence

- `tim04_project_switch_reattach`: new/open/reload receipt、registry rebuild複数回、registry rebuild failure、media root unavailable、composition failure、plugin endpoint count=1/`published_inactive` を観測。
- `pc_c4_webview_composition`: boot empty-registry composition非回帰、project recreate後の re-attach contractを観測。
- `sf03_session_engine`: session engine接続と generation publication semantics非回帰。

## pstack Verification

- Runtime Verification: Pass。production `project.new/open/reload` surfaceと production composition helperを通る 6 oracle が実行証拠。
- Formal Verification: NotApplicable。本 sliceは新たな形式的検証対象プロトコルを追加せず、型付き receiptと regression oracleで検証した。
- session subagent review: NotRun。workerは sub-dispatch禁止で、self-reviewと focused oracleを優先した。

## 残件

restore-at-attach、undo/history provenance、Strict/Standard surface、external dependency evidence、real ABI/EXT-L3、docs index整備（Coordinator）を残す。branch CIは workflow_dispatch専用で routine gateではなく、push後の check-run有無を PR に記録する。
