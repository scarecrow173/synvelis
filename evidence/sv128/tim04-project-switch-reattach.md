# TIM-04 project-switch engine re-attach evidence (synvelis#128)

## 対象

- base: `f305ab2f`（最終検証前に取り込んだ origin/main）
- 検証 head: `f41d314f852ffeefb89b9778e5db931777dcc217`（evidence commit前）
- OS/Arch: Windows x86_64、Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- ruviform resolved rev: `437aaa8ab81a23c92915573dcd56c50fbb817899`（pin変更なし）

本 slice は re-attach infrastructure と typed receipt のみを主張する。plugin state restore-at-attach、state continuity、Exact/BitExact、real ABI、GUI/EXT-L3、Issue #128 全体 close は主張しない。needs-fix passでは editor host pairing世代管理、dock restore順序、publish failure分類を修正した。

## Canonical lanes

| lane | verdict | evidence |
| --- | --- | --- |
| `mise run fmt-check` | InfrastructureFailure (dispatch worktree) / Pass (mirror) | dispatch worktreeでは `os error 206`。verification-only mirror `/c/sv128rafix` を `f41d314` で作成し同一 HEAD で exit 0。mirrorは commitせず削除 |
| `mise run check synvelis-app` | Pass | exit 0 |
| `mise run lint synvelis-app` | Pass | exit 0 |
| `mise run test synvelis-app --test tim04_project_switch_reattach` | Pass | 8 passed / 0 failed |
| `mise run test synvelis-app --test pc_c4_webview_composition` | Pass | 3 passed / 0 failed |
| `mise run test synvelis-app --test sf03_session_engine` | Pass | 5 passed / 0 failed |
| `mise run test synvelis-app --test plugin_dock` | Pass | 39 passed / 0 failed（needs-fix範囲の補助回帰） |
| `mise run test-rt` | Pass | exit 0 |
| `mise run check-headless-deps` | Pass | exit 0、12 headless cratesにGUI framework依存なし |

`test-rt` は同一 shell pipeline内で exit 0を確認した。cargo直接実行は補助証拠（canonical=mise）であり、fmtの補助確認に `cargo fmt -p synvelis-app` を実行した。full `mise run test synvelis-app` は今回のneeds-fix canonical再実行対象外で、前回 pass済みのまま再実行していない。

## Oracle evidence

- `tim04_project_switch_reattach`: new/open/reload receipt、registry rebuild複数回、registry/media/composition failureでの `plugin_editor_host=not_installed`、plugin endpoint count=1/`published_inactive`、dock restoreが fresh generation hostへ照合すること、publish failureが `outcome=degraded` / `revision_publish=failed` となることを観測。
- `plugin_dock`: PD-07 logical restore、project boundary収斂、unknown instance rejectの既存 semantics非回帰。
- `pc_c4_webview_composition`: boot empty-registry composition非回帰、project recreate後の re-attach contractを観測。
- `sf03_session_engine`: session engine接続と generation publication semantics非回帰。

## pstack Verification

- Runtime Verification: Pass。production `project.new/open/reload` surfaceと production composition helperを通る 8 oracle が実行証拠。
- Formal Verification: NotApplicable。本 sliceは新たな形式的検証対象プロトコルを追加せず、型付き receiptと regression oracleで検証した。
- session subagent review: NotRun。workerは sub-dispatch禁止で、self-reviewと focused oracleを優先した。

## 残件

restore-at-attach、undo/history provenance、Strict/Standard surface、external dependency evidence、real ABI/EXT-L3、docs index整備（Coordinator）を残す。branch CIは workflow_dispatch専用で routine gateではなく、push後の check-run有無を PR に記録する。
