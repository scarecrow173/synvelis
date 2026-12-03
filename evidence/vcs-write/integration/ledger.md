# VCS-W06 同一 SHA の統合実走台帳

#760 の目的は write/merge の独立 Oracle による統合証拠である。今回の基準 main と検証対象コードは `f23208c2c17d52cae76306af390b1eb7a372ebb2`。
既存 first slice、push/commit 中断 slice はこの main に統合済みのため、製品とテストを変更せず既存 Case を同じ SHA で再実行した。
今回の差分は再実行スクリプト・文書・証拠のみ。#97、`evidence/sv760/`、[push 台帳](../ledger.md)、[commit 台帳](../commit-cancel/ledger.md) の Pass を転記しない。

Repo は `scarecrow173/synvelis`、Windows `10.0.26300.0` / x64、Rust `1.99.1`、Git `2.54.0.windows.1`、mise `2026.11.2`、既定 Feature。
Ruviform 解決 SHA は `29ee79587b4c80327e7a6532722a7a519a976c52`。
各行の Repo/SHA・OS/Arch・時刻・コマンド・exit code は [integration-checks.json](integration-checks.json) と [checks.json](checks.json) を継承する。
保証強度は Example Tested。形式的証明と製品全体の受入は別である。

## Case 台帳

L は `mise run test-vcs-write`、T は `mise run test-vcs-write-timeout`。
S/P/W は integration-checks.json に記録した package 限定 mise test の各 target。
全 Case の要求状態は Required。EXT-L3 の HTTP/SSH・実認証はこの slice では Deferred / NotRun。
部分 Case の Pass は親 Case の未実施範囲を充足しない。

| Case | 入力 | 独立 Oracle / 期待 | 観測 / verdict | 再実行 |
| --- | --- | --- | --- | --- |
| VCSW-E2E-01 | 選択内外の編集 | CLI staged blob / parent / tree / object と fresh History の一致、選択外未 stage | Pass。staged blob、parent/tree/content と History が一致、選択外は未 stage | L `vcsw_e2e_01_stage_commit_history` |
| VCSW-E2E-02 | Stage / Commit / file Push | CLI remote ref/store が承認対象と一致、tracking/index 不変 | Pass。remote tip/store が承認対象に一致、tracking/index 不変 | L `vcsw_e2e_02_stage_commit_push` |
| VCSW-E2E-03 | SHA-1/SHA-256、primary/linked | 両方向で反対 worktree の HEAD/index/status/file 不変 | Pass。2 format、両方向で非干渉を確認 | L `vcsw_e2e_03_linked_worktrees` |
| VCSW-E2E-04 headless | 同一 project の 2 view | 別 view ID、query 結果の OID と Live/Committed の整合 | Pass。FakeWindowHost の 2 view で一致。実 Window は NotRun | W `vcsw_e2e_04_and_06_diverged_apply_save_commit_and_query` |
| VCSW-E2E-04 GUI-L2 | 実 2Window | OS Window/入力/表示と committed OID の整合 | NotRun。GUI fixture 未構築、headless 成功で代替しない | Windows 実 GUI の後続 Case |
| VCSW-E2E-05 | preview 後の remote concurrent move | CLI ref/store は競合側、receiver 未実行、再 preview Diverged | Pass。RemoteChanged、再 preview Diverged、non-fast-forward 拒否と receiver 未実行を確認 | L `vcsw_e2e_05_stale_remote_preview` |
| VCSW-E2E-06 | diverged / resolve / Apply / save / Commit | CLI 共通祖先、save/reload bytes と commit blob 一致、Undo は一度 | Pass。assertion で照合。save bytes を作業ファイルへ転記する test-only bridge を含む | W `vcsw_e2e_04_and_06_diverged_apply_save_commit_and_query` |
| VCSW-FAULT-01 | pre-commit exit 23 | CLI HEAD/index/store 不変、型付き拒否、lock/scratch なし | Pass。HookFailed(PreCommit)、commit OID なし、永続状態不変、残留物なし | L `vcsw_fault_01_rejected_commit_hook_is_atomic` |
| VCSW-FAULT-02-A/B/C local | 公開後 cancel / 公開前 cancel / 60 秒 deadline | A/C は UnknownOutcome→RemoteAtTarget、再送 UpToDate、受信一度。B は RemoteAtExpected、ref/store 不変 | Pass。A/B/C の assertion が合格。C は cancel せず 67.82 秒で終了、受信一度 | L の `vcsw_fault_02_*`、C は T |
| VCSW-FAULT-02 transport | HTTP/SSH の切断・timeout | 実 protocol の失敗、再照合と二重公開防止 | Deferred / NotRun。file hook 待機を外部 network の証拠へ昇格しない | 制御可能な protocol server の EXT-L3 |
| VCSW-FAULT-03 Stage 実行途中 | 16 path、index.lock 生成後 cancel | CLI HEAD/status/index listing と生 index 不変、Cancelled、Restored、lock/scratch なし | Pass。11 件の W01 target 内で既存 Case が実走、観測 JSON の index_bytes_equal/index_listing_equal は true、recovery は Restored | S `vcsw_stage_05_cancel_after_index_lock_is_created` |
| VCSW-FAULT-03 Git 事前・Commit 実行途中 | stage/commit/push 事前 cancel、2 format × commit hook | CLI ref/index/object/file 不変または単一公開、Receipt 区別、再送後 hook 一度 | Pass。事前三操作 Cancelled。公開前 6 入力 Cancelled、公開後 2 入力 UnknownOutcome、元 provider の再送 Committed / fresh provider UnknownOutcome、再公開と hook の再実行なし | L の `vcsw_fault_03_*` |
| VCSW-FAULT-03 Apply | Pending 永続化後 cancel | Live/revision/ID/Undo 不変、disk journal は failed/cancelled | Pass。Cancelled、revision 0、Undo なし、journal bytes の terminal を照合 | P `vcsw_fault_03_merge_cancel_after_pending_is_durable` |
| VCSW-FAULT-04 Git | 実 commit process kill / foreign index.lock | CLI ref/index/store と残留物、再開後単一 commit、外部 lock 保持 | Pass。live child 中 IndexLocked、kill 後再開で objects 8→9、scratch 1→0、再送で単一 commit、foreign lock 保持 | L の `vcsw_fault_04_*` |
| VCSW-FAULT-04 Apply 再開 | terminal publish 失敗後に bundle/journal 再読込、pre/post/不一致 image | Applied/Failed/JournalIndeterminate の区別、再送で journal/Live/revision/Undo 不変 | Pass。postimage は Applied/revision 1/Undo 1→0、preimage は Failed/revision 0/Undo 0。別編集を含む image は JournalIndeterminate。実 Apply process kill は NotRun | P の `vcsw_fault_04_*` |
| VCSW-FAULT-05 | missing asset / opaque state / schema mismatch と適用可能な別編集 | conflict を保持し、clean subset を適用しない。Live/revision/Undo/journal 不変 | Pass。3 入力を拒否、revision 0、Undo なし、journal directory 未作成 | P `vcsw_fault_05_unverifiable_inputs_never_apply_clean_subset` |
| VCSW-FAULT-06 headless 補助 | commit/Apply 両ゲート待機中に RT ingress 64 件 | release 前に進行、alloc/realloc/dealloc 増分 0、warmup 含む 65 件 drain、拒否 0 | Pass。composition 内の allocator assertion と drain assertion が合格 | W `rt_case::rt_vcsw_fault_06_active_record_ingress` |
| VCSW-FAULT-06 製品 callback | RT active と同一 project/session の write/merge | 本番 audio callback の処理分離と継続 | NotRun。既存 headless 補助は別 session、製品 callback との接続 fixture 未構築 | 後続の製品 callback Case |
| VCSW-FAULT-07 local | synthetic URL/ticket/hook stderr | 子プロセス stdout/stderr と配布証拠に canary なし、remote ref 不変 | Pass。子プロセス出力に canary なし、remote ref 不変。配布証拠 scan も合格 | L `vcsw_fault_07_diagnostics_exclude_canaries`、audit.ps1 |
| VCSW-FAULT-07 実認証 | credential resolver / HTTP/SSH | 実認証のログ・Receipt に秘密なし | Deferred / NotRun。実 credential は本 slice で記録・利用しない | EXT-L3 |
| VCS-W-RCP-01 | 実 Commit と bare Push 拒否、Render 成功/失敗 fixture | CLI SHA/commit bytes 不変、attach registry、OnCommit Unsupported、異なる Receipt | Pass。SHA/bytes 不変、成功時 registry 1 件、Render 失敗時 0 件。CommitUnsupported/CommitPushFailed と WorkerFailure を区別。fixture executor/in-memory registry の契約試験 | W `vcsw_rcp_01_commit_render_contract_composition` |

## 再実行と検証記録

1. `pwsh -NoProfile -File evidence/vcs-write/integration/run.ps1`
2. `pwsh -NoProfile -File evidence/vcs-write/run-checks.ps1 -EvidenceDirectory evidence/vcs-write/integration`
3. `pwsh -NoProfile -File evidence/vcs-write/integration/audit.ps1`

S/P/W の完全ログは [Stage](stage.log)、[merge](merge.log)、[composition](composition.log)。library runner のログは末尾 60 行である。
両 runner は先行 slice の証拠を保持する。再実行時は今回の integration ディレクトリのログと JSON を更新するため、過去 run を保管する場合は別 worktree 等で実行する。

| コマンド | exit code / Windows x64 の結果 |
| --- | --- |
| S: `mise run test synvelis-library --test vcs_w01_stage_apply -- -- --nocapture` | 0 / Pass。11 passed |
| P: `mise run test synvelis-project --test vcs_w06_merge_faults -- -- --nocapture` | 0 / Pass。5 passed |
| W: `mise run test synvelis-workspace --test vcs_w06_composition -- -- --nocapture` | 0 / Pass。3 passed |
| `mise run fmt-check` | 1 / Fail（Environment）。Windows os error 206 |
| `mise exec -- cargo fmt -p synvelis-library -- --check` | 0 / Pass。補助証拠、canonical は mise task |
| `mise run check synvelis-library` | 0 / Pass |
| `mise run lint synvelis-library` | 0 / Pass |
| `mise run test synvelis-library` | 0 / Pass。deadline Case は ignored、専用 T で別実行 |
| `mise run test-vcs-write` | 0 / Pass。13 passed、1 ignored、59.30 秒 |
| `mise run test-vcs-write-timeout` | 0 / Pass。1 passed、67.82 秒 |
| `mise exec -- prek run --all-files` | 初回 1、ログ整形時 1、最終 0 / Pass |
| `audit.ps1` | 0 / Pass。検証対象不変、観測行、証拠 canary、ローカルリンク、diff-check |

library runner 全体は exit 1。全体 fmt の環境制限と初回 prek の失敗を含み、個別の package/test 成功を runner 全体の Pass へ変換しない。
初回の checks.json と [prek.log](prek.log) を保持し、[ログ整形時](prek-normalize.json) と [最終再実行](prek-final.json) を区別する。
hook は decisions.tsv の混在改行と Git ログ末尾の空行を正規化した。観測行の内容は保持した。
検証対象コードと依存設定が baseline から変わっていないこと、配布証拠の canary scan とリンク確認は [audit.json](audit.json) に記録した。

RT Case の追加・変更はないため、workspace 全体の `mise run test-rt` は NotRun。composition 内の RT Case の合格と区別する。
macOS/Linux OS-L1 は Required / NotRun。この Windows 環境では実行不能。macOS/Linux GUI-L2・EXT-L3 は Deferred / NotRun。
Windows の実 GUI、製品 callback、実 Apply process kill、外部 protocol/認証は上記のとおり未実施であり、#760 は未受入のまま close しない。

Runtime Verification は実 Git と CLI、disk journal、save/reload、Undo、allocator の assertion。Formal Verification は NotRun。
Test Behavior, Not Implementation 原則に従い既存 public port と外部観測を再利用した。deslop は自己確認。swarm、no-comments の別 agent、cross-model trail review は Dispatch の単独作業指定により NotRun。
ローカル検証は変更範囲の検証。統合検証は merge 後の対象 SHA の CI 証拠を Coordinator が確認する。
docs index は Coordinator が統合時に整備する。
