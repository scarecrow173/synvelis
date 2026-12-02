# VCS-W06 書き込み・マージ統合検証

ローカル実行: Windows x64、OS `10.0.26300.9974`、Rust `1.99.1` (`x86_64-pc-windows-msvc`)、Git `2.54.0.windows.1`、mise `2026.11.2`。対象は `scarecrow173/synvelis`。fetch した `origin/main` は `998ca68b431f0d80d1c1e899836eeef292e7459b`、Ruviform 解決 rev は `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。既定 Cargo Feature、実 Git CLI、一時ディレクトリを使用した。

最終検証のテストコード HEAD: `b4d67f07341240eed216f03dfa9e27708db4e660`。後続のコミットは文書と本台帳のみ。探索 JSON は指定パスと参照元 worktree に存在しなかったため、Dispatch に転記された前提差分と risk、および Issue 本文を用いた。

**受入未達。** この台帳は W06 のローカル観測を記録する。read-only/restore の既存証拠を流用していない。対象 main SHA の必須 CI が統合検証であり、ローカルの Pass では代替しない。

## Windows OS-L1 Case 台帳

すべて `Required`。補助試験では結合範囲を明記する。L/P/W は下記のテスト target。表のテスト名を個別実行する例: `mise run test synvelis-library --test vcs_w06_git vcsw_fault_04_commit_process_interruption -- -- --nocapture`。

| Case・環境 | 独立 Oracle / 期待 | Windows 実測 / verdict | Target / テスト名 |
| --- | --- | --- | --- |
| `VCSW-E2E-01` 実 Git | index blob、branch/HEAD、parent/tree、object 数、選択外 status を CLI で観測。History が同じ commit と本文を返す。 | 選択パスのみ Stage、commit object が 1 増加、親は準備 HEAD。選択外は未 stage。独立 reader の OID・親・本文が一致。**Pass** | L `vcsw_e2e_01_stage_commit_history` |
| `VCSW-E2E-02` 実 Git・file remote | remote ref/inventory が承認した tip/store に一致。ローカル index・tracking は不変。 | remote tip と全 object inventory がローカル発行結果に一致。tracking は Push 前の base、index・作業状態は不変。**Pass** | L `vcsw_e2e_02_stage_commit_push` |
| `VCSW-E2E-03` linked worktree | 別 gitdir/index と共通 gitdir。両側を順に更新し、反対側の branch/index/status/ファイルに差がない。 | 空白付き linked パスで SHA-1 40 桁・SHA-256 64 桁。どちらも別 index/共通格納先を確認し、反対側の観測値は不変。**Pass** | L `vcsw_e2e_03_linked_worktrees` |
| `VCSW-E2E-04` headless | 二つの独立 History view が CLI の commit OID を観測し、それぞれの Committed/Live snapshot が期待する二つのトラック名を返す。 | FakeWindowHost 上で 2 window / 2 view。両端点が committed OID と固定 fixture の編集結果に一致。**Pass**（headless のみ） | W `vcsw_e2e_04_and_06_diverged_apply_save_commit_and_query` |
| `VCSW-E2E-05` file remote・別 writer | 古い承認で remote を更新しない。検査時の remote ref/inventory と tracking を保持、receiver 未実行。 | 古い承認は `RemoteChanged`、再照合は `Diverged`、再承認は `RejectedNonFastForward`。ref/inventory 不変、receiver marker なし。**Pass** | L `vcsw_e2e_05_stale_remote_preview` |
| `VCSW-E2E-06` 実 Git・bundle | CLI の共通祖先と分岐、Saved HEAD と Git の適用直後の不変性、明示保存・再読込、Undo 1 回、発行された commit blob を検査。 | 左右 1 commit ずつの分岐、1 競合を Theirs で解決し、非競合の bass 編集も反映。明示保存前の Saved HEAD・Git 不変。再読込一致、Undo 1 回、製品 Commit の blob が保存 snapshot とバイト一致。**Pass**（手動接続） | W `vcsw_e2e_04_and_06_diverged_apply_save_commit_and_query` |
| `VCSW-FAULT-01` pre-commit fault | hook 実行痕跡と失敗 receipt、HEAD/index/object 不変、lock/scratch なし。 | hook exit 23、`HookFailed(PreCommit)`、commit OID なし。CLI/inventory に差なし、残留物なし。**Pass** | L `vcsw_fault_01_rejected_commit_hook_is_atomic` |
| `VCSW-FAULT-02` file remote ACK gap | ACK 前に公開された ref を読み、再照合と再試行で receiver 回数・object・ref が変わらないことを検証。 | post-receive 停止中に ref 公開済み、送信をキャンセルして `UnknownOutcome`、fresh reader は `RemoteAtTarget`、再試行は `UpToDate`。receiver 1 回、inventory と tracking 不変。**Pass**（切断相当の注入。実時間の deadline 発火や外部ネットワークは未実施） | L `vcsw_fault_02_ack_gap_rechecks_without_double_push` |
| `VCSW-FAULT-03` → `03-A` Git / `03-B` Apply | Git 三操作の cancel 前後の ref/index/object/file。Apply の durable `Pending` 直後は Live・revision・ID・Undo 不変で terminal journal が cancelled。 | Stage/Commit/Push は事前 cancel を受理し状態不変。Apply は `Cancelled`、Undo 0 件、ディスク上に `Failed` / `cancelled` 1 件のみ。**Pass** | L `vcsw_fault_03_pre_dispatch_cancel_preserves_git` ・ P `vcsw_fault_03_merge_cancel_after_pending_is_durable` |
| `VCSW-FAULT-04` → `04-A` 実 process kill | pre-commit 中にプロセスを kill 後、ref・index・object 不変。再起動後に残留物なしで安全に続行できることを要求。 | ref・index・object は不変。`index_lock=true scratch_dirs=1 retry=Rejected(BackendFailure)`。次の Commit が行えない。**Fail** | L `vcsw_fault_04_commit_process_interruption`（状態を採取する probe。テストの exit 0 は回復 Pass ではない） |
| `VCSW-FAULT-04` → `04-B` Apply terminal 書き込み障害 | `Pending` をディスクで観測。bundle と journal の再オープン後、二重適用せず結果が確定することを要求。 | 最初の適用は 1 回、Undo 1 回。再オープン後は `JournalIndeterminate`、revision 1・Undo 0 件・journal bytes 不変で `Pending` が残る。**Fail**（再起動相当の fault injection。Apply の実 process kill は **NotRun**） | P `vcsw_fault_04_reopened_apply_with_pending_but_no_history` |
| `VCSW-FAULT-05` headless fault injection | asset 欠落・opaque plugin・schema mismatch ごとに空でない競合。別の編集を混ぜても Live、revision、Undo、ディスクは不変。 | 入力別の競合を保持。選択を与えても `Unsupported(Unverifiable)`、部分変更・journal 作成なし。**Pass** | P `vcsw_fault_05_unverifiable_inputs_never_apply_clean_subset` |
| `VCSW-FAULT-06` → `06-A` active RT ingress / `06-B` 本番接続 | 2 非 RT 操作を止めている間に RT ingress が進み、alloc/realloc/free が 0、投入した全件が drain される。本番 callback でも同様の隔離を確認する。 | `06-A` 64 計測イベント（warm-up 込み 65 件）全件受理、allocator 差 0、解放前に完了。**Pass**（headless 補助）。`06-B` write/merge UI orchestration と audio callback の接続なし。**NotRun**（親 Case の製品判定） | W `rt_case::rt_vcsw_fault_06_active_record_ingress` |
| `VCSW-FAULT-07` synthetic canary | remote URL・ticket・hook stderr を含む入力で、子プロセス出力、Debug/receipt、配布証拠を走査。 | Stage/Commit/push の診断、pre-commit と receiver stderr を通過した子プロセスの stdout/stderr に canary なし。credential 付き URL は `Unsupported`、bare remote ref 不変。実認証は未実施。**Pass**（ローカルのみ） | L `vcsw_fault_07_diagnostics_exclude_canaries` |
| `VCSW-RCP-01` = `VCS-W-RCP-01` 実 Git＋RCP | Git SHA/commit object bytes と artifact registry。Commit 非対応で job なし、Push と Render の失敗を別の型で観測。 | artifact は元の SHA と snapshot digest に attach、HEAD/object bytes 不変。`Unsupported(vcs-commit)` では job なし、実 Push 拒否は `CommitPushFailed`、注入 Render 失敗は `BoundaryFailed(WorkerFailure)`。**Pass**（テスト内で port を接続。本番の自動 OnCommit adapter は **NotRun**） | W `vcsw_rcp_01_commit_render_contract_composition` |

| Target | 再現コマンド（canonical = mise） |
| --- | --- |
| L | `mise run test synvelis-library --test vcs_w06_git -- -- --nocapture` |
| P | `mise run test synvelis-project --test vcs_w06_merge_faults` |
| W | `mise run test synvelis-workspace --test vcs_w06_composition -- -- --nocapture` |

CLI の `git add` / `git commit` は初期状態と分岐入力、別 writer による remote 進行、診断試験の入力だけを構成する。被検証の Stage と Commit を代替しない。`write-tree` は intent の準備操作であり、Commit 前後の inventory 比較はその後に開始する。

## Windows 実行記録

| コマンド | OS | Exit / Verdict | 観測 |
| --- | --- | --- | --- |
| `mise run fmt-check` | Windows | 1 / Fail | 既知のコマンド長制限 `os error 206`。全 workspace の fmt は未合格。 |
| `mise exec -- cargo fmt -p synvelis-library -- --check` | Windows | 0 / Pass | 補助証拠（canonical = mise の `fmt-check`）。 |
| `mise exec -- cargo fmt -p synvelis-project -- --check` | Windows | 0 / Pass | 同上。 |
| `mise exec -- cargo fmt -p synvelis-workspace -- --check` | Windows | 0 / Pass | 同上。 |
| `mise run check synvelis-library` | Windows | 0 / Pass | all-targets。 |
| `mise run check synvelis-project` | Windows | 0 / Pass | all-targets。 |
| `mise run check synvelis-workspace` | Windows | 0 / Pass | all-targets。 |
| `mise run lint synvelis-library` | Windows | 0 / Pass | warnings denied。 |
| `mise run lint synvelis-project` | Windows | 101 → 0 / Pass | 初回は新規 test の empty assertion を検出。修正後再実行。 |
| `mise run lint synvelis-workspace` | Windows | 101 → 101 → 0 / Pass | 初回は新規 test の長さ、raw string、empty assertion。2 回目の長さ警告も fixture 分割で解消。 |
| `mise run test synvelis-library` | Windows | 0 / Pass | 352 passed、0 failed、0 ignored。W06 は 9 本。 |
| `mise run test synvelis-project` | Windows | 0 / Pass | 712 passed、0 failed、3 ignored（既存の別 lane）。W06 は 3 本。 |
| `mise run test synvelis-workspace` | Windows | 0 / Pass | 539 passed、0 failed、1 ignored（既存の別 lane）。W06 は 3 本。 |
| `mise run test-rt` | Windows | 0 / Pass | 181 passed、0 failed、10 ignored（既存の別 lane）。`06-A` は実行済み。`06-B` は対象外。 |
| L/W target と crash probe（上記再現式） | Windows | 1 → 0 / Pass | 初回の `--` が一つ不足し CLI 解析で終了。区切りを修正して再実行し、crash probe の残留物と再試行結果を取得。 |
| 一時ログ・配布証拠の canary 走査 | Windows | 1 / Pass | `rg -l` の exit 1（該当なし）。値は配布証拠に記録しない。 |
| `git diff --check`・追加 Markdown のローカルリンク検査 | Windows | 0 / Pass | 文書と台帳の相対リンク・front matter の `docs/` 参照先を確認。 |

Runtime Verification は上記 Case と対象を限定した実走結果。Formal Verification は NotRun（製品実装と既存 proof は変更せず、独立した runtime oracle を追加）。pstack の別 agent による検証は Dispatch の委譲禁止に従い行っていない。

## 非ローカル・未実施の lane

| OS・環境 | Level | 状態 / 結果 | 理由 / 後続 |
| --- | --- | --- | --- |
| macOS・Linux | OS-L1 | Required / NotRun | Windows ホストでは未実走。既存の Daily Full CI か手動 Full CI で main SHA と Case の実行結果を Coordinator が確認。 |
| ローカル file transport の実 deadline 発火 | OS-L1 | Required / NotRun | ACK の実測は hook 停止後の cancel 注入。deadline を待つ試験は別途実行する。 |
| Windows 2Window / conflict UI | GUI-L2 | Required / NotRun | 製品の write/merge UI を通る fixture がない。実 Window・入力・表示・適用を後続で検証。 |
| macOS・Linux の実 2Window / conflict UI | GUI-L2 | Deferred / NotRun | OS ごとの GUI 受入の昇格時に実測する。 |
| 実 HTTP/SSH・credential・外部 network failure | EXT-L3 | Deferred / NotRun | File transport と合成 credential だけを使用。対応 transport と制御可能な外部テスト環境を用意して実測する。 |
| main の対象 SHA | OS-L1 / GUI-L2 / EXT-L3 | 未判定 / NotRun | 未マージ。既存 CI の結果と実環境の結果を別々に確認する。 |

## 追跡すべき製品課題

- W02: process kill 前に取得した `index.lock` と作成した scratch の所有権を再起動後に判別し、安全に回復して commit 再試行を可能にする。ロックを無条件削除すると並行 Git writer を破壊しうるため、W06 内では修正しない。
- W05: terminal journal が失われ、Undo 履歴のない writer を開き直したときの persist/reconcile 契約を決める。現状は `JournalIndeterminate` で安全側に停止するが、自動で確定しない。
- GUI と RT: Write/merge の製品経路が接続された後に、実 2Window/conflict UI と active audio callback の組み合わせを対象 SHA で検証する。
