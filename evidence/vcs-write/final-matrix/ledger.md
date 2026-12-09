# VCS-W06 write/merge 最終統合・故障 matrix

対象は synvelis#760 の write/merge 系である。実走した Windows lane では不具合を検出しなかったが、Required lane に未実走があるため、本台帳は Issue の受入または Close を主張しない。

## 実行条件

- 検証コード SHA: `8fd8b229ecfeb481a94e3d3a2a603bc7e37dc778`
- Ruviform 解決 SHA: `2cd871a169e6b0c32e38fa946ad129199395cbc9`
- OS/arch: `Microsoft Windows NT 10.0.26300.0` / `X64`
- 工具: Rust `1.99.1`、Git `2.54.0.windows.1`、mise `2026.11.2`、default features
- Assurance level: Example Tested。実 Git CLI、temp repository、bare remote、linked worktree、SHA-1/SHA-256 repository、子プロセス kill、合成 PCM、合成 credential canary を使う。
- 実行入口: [run.ps1](run.ps1)。全コマンドの終了コード・開始/終了時刻は [checks.json](checks.json)、出力は同ディレクトリの `*.log`、局所監査は [audit.ps1](audit.ps1) と [audit.json](audit.json) に残す。
- この SHA の後に追加される差分は docs/evidence/runner のみである。`audit.ps1` が `crates/`、`Cargo.toml`、`Cargo.lock`、`mise.toml` に検証 SHA からの差分がないことを確認する。

## 最終 Case verdict

`Pass` は表の lane で独立 oracle を満たしたことだけを意味する。headless や process-only の Pass を GUI-L2、OS audio、EXT-L3、親 Case の Pass に昇格させない。

| Case / lane | 独立 oracle | 観測 | verdict | 主要な target / log |
| --- | --- | --- | --- | --- |
| `VCSW-E2E-01` | 実 Git temp repo で stage→commit→history を読み、VCS read-only gate に依存しない | 実 Git object/history が期待どおり | Pass | `vcs_w06_git` / [vcs-write.log](vcs-write.log) |
| `VCSW-E2E-02` | bare remote へ push し、remote ref と object publication を再読込で照合 | publication 1 回、remote 側で確認 | Pass | `vcs_w06_git` / [vcs-write.log](vcs-write.log) |
| `VCSW-E2E-03` | 実 Git linked worktree で独立した作業状態を確認 | linked worktree lane 完了 | Pass | `vcs_w06_git` / [vcs-write.log](vcs-write.log) |
| `VCSW-E2E-04` headless | 2 View/2 Window composition で write/merge 後の Live/revision/Undo を照合 | 3 tests pass | Pass | `vcs_w06_composition` / [composition.log](composition.log) |
| `VCSW-E2E-04` GUI-L2 | 実 2 Window GUI で操作・表示を確認 | 実 GUI lane なし | Required / NotRun | なし |
| `VCSW-E2E-05` | stale remote/non-fast-forward を fail-closed で返し、状態を壊さない | 実 Git fault lane 完了 | Pass | `vcs_w06_git` / [vcs-write.log](vcs-write.log) |
| `VCSW-E2E-06` headless | diverged merge、Controlled Apply、save/commit/undo を独立 digest/revision で照合 | composition test pass | Pass | `vcs_w06_composition` / [composition.log](composition.log) |
| `VCSW-E2E-06` GUI-L2 | 実 conflict UI で diff/choice/result を確認 | 実 GUI lane なし | Required / NotRun | なし |
| `VCSW-FAULT-01` | hook failure が commit/push publication を二重化しない | hook fault lane 完了 | Pass | `vcs_w06_git` / [vcs-write.log](vcs-write.log) |
| `VCSW-FAULT-02` A/B/C local | 公開前 cancel、公開後 cancel、60 秒 deadline recheck を区別し、二度 push しない | 13 tests pass・1 ignored を別 task で 1 pass | Pass | [vcs-write.log](vcs-write.log), [vcs-write-timeout.log](vcs-write-timeout.log) |
| `VCSW-FAULT-02` external transport | 実 HTTP/SSH transport、実 credential resolution、外部 network failure | fixture 外 | Deferred / NotRun | なし |
| `VCSW-FAULT-03` | publish 前後の cancel が `Cancelled`/unknown outcome を区別し retry で publication 1 回に留める | SHA-1/SHA-256、pre/post、各 hook の観測行あり | Pass | `vcs_w06_git` / [vcs-write.log](vcs-write.log) |
| `VCSW-FAULT-04` write journal | journal `Pending` 再開で clean subset を適用せず、terminal digest/revision/undo を照合 | `Applied` と `Failed` の両方を観測、5 tests pass | Pass | `vcs_w06_merge_faults` / [merge-faults.log](merge-faults.log) |
| `VCSW-FAULT-04` process recovery | apply 前後で子プロセスを killし、再オープン時に terminal outcome へ収束する | `before_apply=true/false`、replay=2、undo=0、1 test pass | Pass | `vcs_w06_process_recovery` / [process-recovery.log](process-recovery.log) |
| `VCSW-FAULT-05` | unverifiable merge inputs を fail-closed で拒否する | 5 tests pass の一部として観測 | Pass | `vcs_w06_merge_faults` / [merge-faults.log](merge-faults.log) |
| `VCSW-FAULT-06` ingress | active record/write ingress が RT callback thread に入らない | ingress test pass | Pass | `vcs_w06_composition` / [composition.log](composition.log) |
| `VCSW-FAULT-06-process` | pending apply 中も 64 block・8192 frame 処理し、PCM と allocator を照合 | `alloc=0 realloc=0 dealloc=0`、apply=Applied | Pass | `vcs_w06_rt` / [player-rt.log](player-rt.log) |
| `VCSW-S2-SESSION-MERGE-SEAM` | session merge seam の成功/cancel/failure/recovery/no-change で通知と Undo を照合 | 7 tests pass | Pass | `vcs_w06_session_merge` / [session-merge.log](session-merge.log) |
| `VCSW-S1-PLAYER-RT-SPLIT` | prepare/publish/prefetch/collect 分割で callback 72 block・18432 frame・fixture PCM を照合 | thread-local zero allocation、pump_during_callback=0 | Pass | `vcs_w06_rt_split` / [player-rt-split.log](player-rt-split.log) |
| `VCSW-S3-APP-ADAPTER-RT-SPLIT` | app adapter 分割でも session notification と callback/PCM/Undo を照合 | 6 block・1536 frame、pump_during_callback=0 | Pass | `vcs_w06_app_rt_split` / [app-rt-split.log](app-rt-split.log) |
| `VCSW-FAULT-06-PROD-HEADLESS` | production composition と同じ session→engine 非 RT/RT 分割で write/merge 中に callback 72 block・18432 frame・allocator差分0・sample oracle一致 | `journal=Applied`、measured pending 64 block、alloc delta 0、revision `5->6` | Pass | `vcs_w06_prod_headless_rt` / [prod-headless.log](prod-headless.log) |
| `VCSW-FAULT-06-OS-AUDIO` | 実 OS audio device または仮想 endpoint の callback で同じ write/merge oracle を満たす | 実 OS audio lane なし。headless Pass は転用しない | Required / NotRun | なし |
| `VCSW-FAULT-07` local | 合成 credential canary が log/receipt/evidence に出ない | 対象 test pass。監査で証拠ファイルに canary 値なし | Pass | `vcs_w06_git` / [vcs-write.log](vcs-write.log), [audit.json](audit.json) |
| `VCSW-FAULT-07` external credential | 実 HTTP/SSH credential resolution と secret 非流出 | fixture 外 | Deferred / NotRun | なし |
| `VCSW-RCP-01` headless | commit 後に render contract composition が state projection へ反映される | composition test pass | Pass | `vcs_w06_composition` / [composition.log](composition.log) |
| production automatic `OnCommit`→Render | production app の自動 `OnCommit` から Render attach まで確認 | production automatic wiring の検証 lane なし | Deferred / NotRun | なし |
| input boundary / `input_writer` | 外部入力 production graph で write/merge 非干渉を確認 | production graph を構成できない | Deferred / NotRun | なし |

## 実行コマンドと結果

[checks.json](checks.json) の 28 コマンドはすべて exit 0 である。Case lane の要約は次のとおりである。

| command | 結果 |
| --- | --- |
| `mise run fmt-check` | Pass |
| `mise run test-vcs-write` | 13 passed / 0 failed / 1 ignored（deadline Case は別 lane） |
| `mise run test-vcs-write-timeout` | 1 passed / 0 failed / 0 ignored |
| `mise run test synvelis-library --test vcs_w01_stage_apply` | 11 passed / 0 failed |
| `mise run test synvelis-project --test vcs_w06_merge_faults` | 5 passed / 0 failed |
| `mise run test synvelis-project --test vcs_w06_process_recovery` | 1 passed / 0 failed |
| `mise run test synvelis-workspace --test vcs_w06_composition` | 3 passed / 0 failed |
| `mise run test synvelis-workspace --test vcs_w06_session_merge` | 7 passed / 0 failed |
| `mise run test synvelis-player --test vcs_w06_rt` | 1 passed / 0 failed |
| `mise run test synvelis-player --test vcs_w06_rt_split` | 1 passed / 0 failed |
| `mise run test synvelis-app --test vcs_w06_app_rt_split` | 1 passed / 0 failed |
| `mise run test synvelis-app --test vcs_w06_prod_headless_rt` | 1 passed / 0 failed |
| `mise run test-rt` | Pass。workspace の `rt_` filter で 0 failed。最後に `0 passed` と出る test target は filter 非対象の target であり失敗ではない |

変更影響 package と direct downstream として `synvelis-library`、`synvelis-project`、`synvelis-workspace`、`synvelis-player`、`synvelis-app` を選び、それぞれ `mise run check <package>`、`mise run lint <package>`、`mise run test <package>` を実行した。15 コマンドはすべて exit 0 である。個別の test target 数と時刻は [checks.json](checks.json) と各 `test-*.log` を正本とする。

## 監査と非流出

[audit.ps1](audit.ps1) は次を fail-closed で確認する。結果は [audit.json](audit.json) に残る。

- 28 コマンドが同一 SHA で exit 0 であること。
- 検証 SHA から `crates/`、`Cargo.toml`、`Cargo.lock`、`mise.toml` が変わっていないこと。
- case 観測行と test count が log に存在すること。
- `vcs_w06_git.rs` が定義する 3 個の合成 canary 値が final matrix の証拠ファイルに存在しないこと。canary 値そのものは台帳へ転記しない。
- 本台帳と更新した docs のローカルリンクが存在すること。
- `git diff --check` が通ること。

## 残る acceptance blocker

次の lane は今回の Windows 実走で Pass にしていない。したがって synvelis#760 の acceptance は未達であり、PR は `Refs #760` に留める。

- macOS/Linux OS-L1 local execution と merged-main CI evidence: Required / NotRun。
- Windows real 2 Window/conflict UI GUI-L2: Required / NotRun。
- `VCSW-FAULT-06-OS-AUDIO`: Required / NotRun。
- external HTTP/SSH transport、real credential resolution、external network failure EXT-L3: Deferred / NotRun。
- production automatic `OnCommit`→Render attach path: Deferred / NotRun。
- input boundary / `input_writer` oracle: Deferred / NotRun。
- Formal verification: 未実施。本台帳は runtime/test evidence であり、形式検証を代替しない。

## 再実行

```powershell
pwsh -NoProfile -ExecutionPolicy Bypass -File evidence/vcs-write/final-matrix/run.ps1
pwsh -NoProfile -ExecutionPolicy Bypass -File evidence/vcs-write/final-matrix/audit.ps1
```
