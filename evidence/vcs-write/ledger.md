# VCS write fault matrix の push 中断 slice 証拠

後続の commit 中断 slice は [別台帳](commit-cancel/ledger.md) に記録する。この台帳の Pass は以下に記載した過去のテストコード SHA の結果である。

Stage / merge / RCP / RT 補助を同じ SHA で再実行した後続の結果は [統合台帳](integration/ledger.md) を参照する。以下の過去の観測値は保持する。

対象リポジトリは `scarecrow173/synvelis`。基準 main は `11b4ebc6cb572b3f0b490b5b48b404583fde4409`。
今回のテストコード SHA とコマンド別の OS/Arch・時刻・exit code は [checks.json](checks.json) に記録する。
検証は Windows x64、Rust 1.99.1、Git 2.54.0.windows.1、既定 Feature、temp repo/bare remote で実行する。
mise は 2026.11.2、Ruviform 解決 rev は `29ee79587b4c80327e7a6532722a7a519a976c52`。

#760 は未受入。旧 `evidence/sv760/` と #97 の結果は今回の Pass へ転記しない。

## Case 台帳

全行は上記 Repo/SHA・Windows x64 OS-L1・既定 Feature を継承する。保証は Example Tested。
Required は Case の要求状態であり、verdict と別である。下表の L は `mise run test-vcs-write`、T は `mise run test-vcs-write-timeout`。
各コマンドの stdout/stderr 末尾は [L ログ](vcs-write.log) と [T ログ](vcs-write-timeout.log) に記録する。
未実施 Case の再実行方法は [既存 Case 一覧](../../docs/test-specs/vcs-w06-integration.md) に従う。

| Case / 要求 | 入力 | 独立 Oracle / 期待 | 今回の観測 / verdict | 再実行 |
| --- | --- | --- | --- | --- |
| VCSW-E2E-01 / Required | 選択内編集と選択外編集 | CLI index blob、parent/tree/object、status と fresh History の一致 | Pass。選択対象のみ発行、parent/tree/content と reader が一致、選択外は未 stage | L `vcsw_e2e_01_stage_commit_history` |
| VCSW-E2E-02 / Required | Stage → Commit → bare Push | remote ref/store は承認対象、local tracking/index は不変 | Pass。remote tip/store は local 発行結果と一致、tracking は元の base | L `vcsw_e2e_02_stage_commit_push` |
| VCSW-E2E-03 / Required | primary/linked、SHA-1/SHA-256 | 別 index/shared store、反対側の HEAD/index/file/status 不変 | Pass。2 object format の両方向で反対側不変 | L `vcsw_e2e_03_linked_worktrees` |
| VCSW-E2E-04 / Required | 2Window の commit/merge 適用 | 各 view の committed OID、Live、実 Window/入力/表示の整合 | NotRun。今回は library のみ。既存 headless composition も再実行せず、実 GUI fixture は未構築 | `mise run test synvelis-workspace --test vcs_w06_composition` と後続 GUI-L2 |
| VCSW-E2E-05 / Required | preview 後に別 writer が remote 進行 | CLI ref/store は競合側のまま、receiver marker なし | Pass。RemoteChanged、再 preview Diverged、再承認 RejectedNonFastForward、receiver marker なし | L `vcsw_e2e_05_stale_remote_preview` |
| VCSW-E2E-06 / Required | diverged → merge → resolve → apply → commit | CLI 共通祖先、save/reload bytes、Undo 1 回、commit blob 一致 | NotRun。既存 workspace Case は変更せず本 slice で再実行しない | `mise run test synvelis-workspace --test vcs_w06_composition` |
| VCSW-FAULT-01 / Required | pre-commit exit 23 | hook marker、HEAD/index/object 不変、lock/scratch なし | Pass。HookFailed(PreCommit)、commit OID なし、状態不変、残留物なし | L `vcsw_fault_01_rejected_commit_hook_is_atomic` |
| VCSW-FAULT-02-A / Required | 公開後 post-receive 停止で cancel | CLI ref 公開済み、UnknownOutcome → RemoteAtTarget → UpToDate、受信 1 回 | Pass。期待した receipt 遷移、受信カウンター once 1 行、ref/store/tracking 不変 | L `vcsw_fault_02_ack_gap_rechecks_without_double_push` |
| VCSW-FAULT-02-B / Required | 公開前 pre-receive 停止で cancel | CLI ref/store と local 状態不変、UnknownOutcome → RemoteAtExpected | Pass。公開前 marker を確認、期待した receipt 遷移、remote/local の状態不変 | L `vcsw_fault_02_cancel_before_publication_reconciles_expected` |
| VCSW-FAULT-02-C / Required | 公開後に cancel せず 60 秒 deadline | cancel flag false、50〜110 秒、A と同じ CLI/ref/store/受信回数 | Pass。cancel なし、UnknownOutcome → RemoteAtTarget → UpToDate、受信 1 回、ref/store/tracking 不変。テスト全体 67.75 秒 | T `vcsw_fault_02_deadline_rechecks_without_double_push` |
| VCSW-FAULT-03 / Required | stage/commit/push 事前 cancel、merge apply 中断 | Git 三操作は ref/index/object/file 不変。Apply は journal terminal と Undo で判定 | Git 部分 Pass。Cancelled と ref/index/object/file 不変。Apply のキャンセルは NotRun。親 Case の全体受入は未達 | L `vcsw_fault_03_pre_dispatch_cancel_preserves_git` と project `vcs_w06_merge_faults` |
| VCSW-FAULT-04 / Required | pre-commit 中 process kill、foreign index.lock、Apply journal 中断 | CLI ref/index/store と scratch 回復、再試行で単一 commit、foreign lock 保持。Apply は journal 再開で二重適用なし | Git 部分 Pass。live child 中は IndexLocked、kill 後の再開は object 総数 8→9、commit は 1 個増加、scratch 1→0、同一意図の再試行は状態不変。foreign lock も保持。Apply の crash/recovery は NotRun。旧台帳の Fail を現 SHA の結果とみなさない | L `vcsw_fault_04_commit_process_interruption` / `vcsw_fault_04_foreign_index_lock_is_not_recovered` と project `vcs_w06_merge_faults` |
| VCSW-FAULT-05 / Required | missing asset / plugin opaque / schema 不整合 | 競合を保持し Live/revision/Undo/journal 不変 | NotRun。既存 project Case は本 slice で再実行しない | `mise run test synvelis-project --test vcs_w06_merge_faults` |
| VCSW-FAULT-06 / Required | RT active 中の write/merge | RT allocator 増分 0 と全イベント drain、本番 callback の分離 | NotRun。RT Case を変更せず `test-rt` も再実行しない。本番接続を headless 結果で代替しない | `mise run test-rt` と製品 callback の後続 Case |
| VCSW-FAULT-07 / Required | synthetic URL/ticket/hook stderr | 子プロセス stdout/stderr の canary 不在、型付き拒否、CLI remote ref 不変 | ローカル Pass。子プロセス診断に canary なし、URL は Unsupported、remote ref 不変。実認証 EXT-L3 は Deferred / NotRun。URL の Unsupported は認証 Pass を意味しない | L `vcsw_fault_07_diagnostics_exclude_canaries` |
| VCS-W-RCP-01 / Required | commit → Render attach、Commit Unsupported、Push/Render 失敗 | CLI SHA/object bytes 不変、artifact registry、異なる receipt 型 | NotRun。既存 alias `VCSW-RCP-01` と同一 Case。#294/#296 の契約は変更しない | `mise run test synvelis-workspace --test vcs_w06_composition` |

`VCSW-FAULT-02` の今回の local 判定は A/B/C 全部の結果で決める。HTTP/SSH 切断を含む外部 transport は別 lane。
Git cancel/crash の部分試験の Pass は merge apply を含む親 Case の Pass を意味しない。

## コマンド検証

詳細の時刻と対象 SHA は [checks.json](checks.json) に記録した。テストコード HEAD は `f695e042872fb851342764827a43ae8bd30087b9`。
後続の変更は文書と証拠のみ。ログは末尾 30 行に限定し、長い行の省略を明示した。

| コマンド | OS / exit code / verdict | 観測 |
| --- | --- | --- |
| `mise run fmt-check` | Windows / 1 / Fail（Environment） | 既知の os error 206。全体 fmt の成功とは扱わない |
| `mise exec -- cargo fmt -p synvelis-library -- --check` | Windows / 0 / Pass | 補助証拠。正規入口は fmt-check |
| `mise run check synvelis-library` | Windows / 0 / Pass | locked / all-targets |
| `mise run lint synvelis-library` | Windows / 0 / Pass | locked / all-targets、warnings denied |
| `mise run test synvelis-library` | Windows / 0 / Pass | package 全体。新規 deadline Case は ignored で別途実行 |
| `mise run test-vcs-write` | Windows / 0 / Pass | 11 passed、0 failed、1 ignored。ignored は専用 deadline Case |
| `mise run test-vcs-write-timeout` | Windows / 0 / Pass | 1 passed、0 failed、0 ignored。67.75 秒で実走完了 |
| `mise exec -- prek run --all-files` | Windows / 初回 1 → 再実行 0 / Pass | 自分の decisions.tsv の混在改行を hook が修正。再実行ですべて Pass。証拠 commit 時の log 末尾空行も hook が修正し、最終 all-files 再実行も Pass |

再実行 runner は `pwsh -NoProfile -File evidence/vcs-write/run-checks.ps1`。
個別コマンドの失敗を隠さず、どれかが非零なら runner も exit 1 を返す。今回も fmt-check の環境制限を含むため runner 全体は exit 1。
配布証拠の canary 不在、追加文書のローカルリンク、diff-check、検証後のテストコード不変は [audit.json](audit.json) に記録した。

## 環境と残る受入

| Lane | 要求 / verdict | 理由と後続 |
| --- | --- | --- |
| macOS/Linux OS-L1 | Required / NotRun | Windows では実走不能。merge 後の対象 main SHA の既存 CI 結果を Coordinator が確認 |
| Windows 2Window / conflict UI GUI-L2 | Required / NotRun | 実 GUI fixture の構築と実 Window/入力/表示の検証が必要 |
| macOS/Linux GUI-L2 | Deferred / NotRun | 利用要件で Required 昇格時に環境を用意 |
| HTTP/SSH、実 credential、外部 network EXT-L3 | Deferred / NotRun | file transport の deadline は外部 transport を通さない |
| merge 後 main SHA | Required / NotRun | 未マージ。ローカル検証は変更範囲の検証。統合検証は merge 後の対象 SHA の CI 証拠 |

Runtime Verification は実 Git と独立 CLI Oracle のみ。Formal Verification は NotRun。
独立 agent の review/swarm/no-comments/trail review は Dispatch の「自分で行い subagent を使わない」指定に従い NotRun。
Test Behavior, Not Implementation 原則により、追加 Case は public port と CLI の外部状態を検査した。
deslop は差分を自分で確認した。production の意味変更、lint 抑制、成功条件の緩和はない。
docs index は Coordinator が統合時に整備する。
