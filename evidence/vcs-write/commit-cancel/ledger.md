# VCS commit hook 中断 slice の証拠

対象は `scarecrow173/synvelis`、基準 main は `30af84f53669c4099fab789998d17f22b592f950`。テストコード SHA は checks.json に記録する。
Windows x64、Rust 1.99.1、Git 2.54.0.windows.1、mise 2026.11.2、既定 Feature の実 Git temp repo/bare remote を使う。
Ruviform 解決 rev は `29ee79587b4c80327e7a6532722a7a519a976c52`。
コマンド別 Repo SHA・OS 版・Arch・時刻・exit code は checks.json に記録する。

この slice は #760 の追加証拠であり、全体受入ではない。[先行台帳](../ledger.md) と #97 の結果を今回の Pass へ転記しない。
全 Case は Required、保証は Example Tested。macOS/Linux OS-L1 は Required / NotRun、Windows GUI-L2 は Required / NotRun。
HTTP/SSH・実 credential の EXT-L3 と macOS/Linux GUI-L2 は Deferred / NotRun。必要な環境がこの Windows headless/local slice にない。

## 最終 Case 一覧

全行の Repo/SHA・OS/Arch は checks.json を継承する。L は `mise run test-vcs-write`、T は `mise run test-vcs-write-timeout`。
実走ログは [通常 Case](vcs-write.log) と [deadline Case](vcs-write-timeout.log)。観測値は各テストの assertion とログで確認した。

| Case | 入力 | 独立 Oracle / 期待 | 観測 / verdict | 再実行 |
| --- | --- | --- | --- | --- |
| VCSW-E2E-01 | 選択内外の編集 | CLI staged blob / parent / tree / 内容と fresh History の一致、選択外未 stage | Pass。staged blob、parent/tree/content と History が一致、選択外は未 stage | L `vcsw_e2e_01_stage_commit_history` |
| VCSW-E2E-02 | Stage / Commit / bare Push | CLI remote ref/store が local tip に一致、tracking/index 不変 | Pass。remote tip/store が承認対象に一致、tracking/index 不変 | L `vcsw_e2e_02_stage_commit_push` |
| VCSW-E2E-03 | SHA-1/SHA-256、primary/linked | 反対 worktree の HEAD/index/file/status 不変 | Pass。2 object format の両方向で反対 worktree 不変 | L `vcsw_e2e_03_linked_worktrees` |
| VCSW-E2E-04 | 2Window | 実 Window/入力/表示と committed OID、Live の整合 | NotRun。GUI fixture 未構築、既存 headless composition も今回は未実行 | 後続 GUI-L2 と `mise run test synvelis-workspace --test vcs_w06_composition` |
| VCSW-E2E-05 | remote concurrent move | CLI ref/store が競合側のまま、receiver 未実行 | Pass。RemoteChanged、再 preview Diverged、non-fast-forward 拒否、receiver 未実行 | L `vcsw_e2e_05_stale_remote_preview` |
| VCSW-E2E-06 | merge / resolve / apply / commit | CLI 共通祖先と commit blob、save/reload bytes、Undo 1 回 | NotRun。library hook 中断の範囲外、既存 Case は未実行 | `mise run test synvelis-workspace --test vcs_w06_composition` |
| VCSW-FAULT-01 | pre-commit exit 23 | CLI ref/index/store 不変、型付き拒否、scratch/lock なし | Pass。HookFailed(PreCommit)、commit OID なし、状態不変、残留物なし | L `vcsw_fault_01_rejected_commit_hook_is_atomic` |
| VCSW-FAULT-02-A/B/C | 公開後 cancel / 公開前 cancel / 公開後 deadline | CLI ref/store と受信カウンター。A/C は RemoteAtTarget、再送 UpToDate、受信 1 回。B は RemoteAtExpected と状態不変 | ローカル A/B/C Pass。期待した再照合と CLI 状態を確認。C は cancel せず 67.84 秒で完了、受信 1 回 | L の `vcsw_fault_02_*`、C は T |
| VCSW-FAULT-03 事前 cancel | stage / commit / push | CLI ref/index/object/file 不変、Cancelled | Pass。三操作とも Cancelled、永続状態不変 | L `vcsw_fault_03_pre_dispatch_cancel_preserves_git` |
| VCSW-FAULT-03 commit 公開前 | 2 object format × pre-commit / prepare-commit-msg / commit-msg の計 6 入力 | entered 後 cancel、hook 正常終了。CLI ref/index/object/file/status 不変、Cancelled、commit OID なし、lock/scratch なし。fresh provider で完了・再送後 commit と post-commit は 1 回 | Pass。6 入力で Cancelled と永続状態不変、残留物なし。各再試行と再送で commit/hook は 1 回 | L `vcsw_fault_03_cancel_during_prepublication_hooks` |
| VCSW-FAULT-03 commit 公開後 | 2 object format × post-commit 待機 | CLI HEAD 進行後 cancel。初回 UnknownOutcome、parent/tree/blob と単一 commit、index/file 不変。元 provider の再送 Committed、fresh provider の再送 UnknownOutcome、object/ref/store と hook 1 回は不変 | Pass。2 入力で初回 UnknownOutcome、元 provider Committed、fresh provider UnknownOutcome。CLI parent/tree/blob が一致し commit/hook は 1 回、再送時状態不変 | L `vcsw_fault_03_cancel_after_commit_publication` |
| VCSW-FAULT-03 残り | stage 実行途中 / merge apply 中断 | stage 永続状態、Apply journal terminal / Live / revision / Undo 不変 | NotRun。stage 中断の決定的 seam は未構築。Apply の既存 Case は未実行。親 Case 全体は未受入 | project `vcs_w06_merge_faults` と stage seam の後続設計 |
| VCSW-FAULT-04 Git 部分 | pre-commit 中 process kill / foreign index.lock | CLI ref/index/store、再開後単一 commit、scratch 1→0、foreign lock 保持 | Pass。live child 中 IndexLocked、kill 後の回復で object 数 8→9、単一 commit、scratch 1→0、foreign lock 保持 | L の `vcsw_fault_04_*` |
| VCSW-FAULT-04 Apply 部分 | journal publish 中断 | 再開後 journal/Live の整合、二重適用なし | NotRun。既存 project Case は未実行。Git 部分の Pass で親 Case を充足しない | `mise run test synvelis-project --test vcs_w06_merge_faults` |
| VCSW-FAULT-05 | missing asset / opaque / schema | conflict 保持、Live/revision/Undo/journal 不変 | NotRun。既存 project Case は未実行 | `mise run test synvelis-project --test vcs_w06_merge_faults` |
| VCSW-FAULT-06 | RT active 中の write/merge | RT allocation 増分 0、全イベント drain、本番 callback の分離 | NotRun。RT Case 未変更、既存 headless 試験と test-rt は未実行。本番 callback 接続は別受入 | `mise run test-rt` と後続の製品 callback Case |
| VCSW-FAULT-07 | synthetic URL/ticket/hook stderr | 子プロセス stdout/stderr と配布証拠に canary なし、CLI remote ref 不変 | ローカル Pass。子プロセス出力に canary なし、URL Unsupported、remote ref 不変。実認証 EXT-L3 は Deferred / NotRun | L `vcsw_fault_07_diagnostics_exclude_canaries` と配布証拠 scan |
| VCS-W-RCP-01 | commit / Render attach、失敗系 | CLI SHA/object bytes 不変、registry と異なる receipt 型 | NotRun。既存 alias VCSW-RCP-01 と同一。#294/#296 は変更せず、既存 Case 未実行 | `mise run test synvelis-workspace --test vcs_w06_composition` |

## 実行手順と限界

`pwsh -NoProfile -File evidence/vcs-write/run-checks.ps1 -EvidenceDirectory evidence/vcs-write/commit-cancel`。
runner は一つでも非零なら exit 1。既知の Windows os error 206 による fmt-check 失敗も成功に変換しない。
package fmt は補助証拠であり、正規入口は mise。ログは末尾 60 行、長い行は明示的に省略する。

| コマンド | Windows x64 / exit code / 結果 |
| --- | --- |
| `mise run fmt-check` | 1 / Fail（Environment）。os error 206 |
| `mise exec -- cargo fmt -p synvelis-library -- --check` | 0 / Pass。補助証拠 |
| `mise run check synvelis-library` | 0 / Pass |
| `mise run lint synvelis-library` | 0 / Pass |
| `mise run test synvelis-library` | 0 / Pass。deadline Case は ignored |
| `mise run test-vcs-write` | 0 / Pass。13 passed、0 failed、1 ignored |
| `mise run test-vcs-write-timeout` | 0 / Pass。1 passed、67.84 秒で実走 |
| `mise exec -- prek run --all-files` | 初回 1、ログ整形の再実行 1、最終 0 / Pass |
| `pwsh -NoProfile -File evidence/vcs-write/commit-cancel/audit.ps1` | 0 / Pass。テストコード不変、8 入力の観測行、証拠 canary scan、ローカルリンク、diff-check |

検証対象テストコードは `1f5a2cd95ae0b04542914983833070cba4afb144`。後続差分は文書・証拠・監査スクリプトのみ。
[checks.json](checks.json) の初回失敗を保持し、[ログ整形時](prek-normalize.json) と [最終 prek](prek-final.json) の再実行を区別した。
hook はログ末尾の空行と混在改行を整形した。ログの内容は保持し、LF と末尾改行を正規化した。
runner 全体は fmt-check と初回 prek のため exit 1。後続の成功は runner 全体の Pass を意味しない。
監査結果は [audit.json](audit.json)。配布証拠に canary 値は記録しない。

初回の開発試験では元 provider の公開後再送も UnknownOutcome と期待して失敗した。既存 [W02 契約](../../../docs/specs/vcs-w02-commit.md) は、hook 正常終了を確認済みの provider が完了 receipt を返すことを明記している。
この期待値を Committed に訂正した。fresh provider は UnknownOutcome のままとし、両経路で hook 実行回数と Git の永続状態を確認する。製品修正や契約の緩和はない。
最初の個別実行は mise/Cargo の二重引数区切り不足で exit 1。最終検証には既存の正規 task を使う。

Runtime Verification は実 Git と CLI Oracle。Formal Verification は NotRun。swarm、no-comments、cross-model trail review は Dispatch の単独作業指定に従い NotRun。
Test Behavior, Not Implementation 原則に従い、既存 public port と CLI を利用した。deslop は差分を自分で確認した。
hook を強制終了する保証、キャンセル latency、外部 network 障害、merge Apply、実 GUI/RT の受入は本試験から導かない。
ローカル検証は変更範囲の検証。統合検証は merge 後の対象 SHA の CI 証拠を Coordinator が確認する。
docs index は Coordinator が統合時に整備する。#760 は close しない。
