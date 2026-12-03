# VCS-W06 RT process と Apply process kill の台帳

Refs #760。PR #824 の既存証拠は保持し、残存 headless Case だけを追加する。
Repo は `scarecrow173/synvelis`。コード SHA、Windows 版、Arch、時刻、コマンドと exit code は `checks.json` に記録する。
Ruviform resolved SHA は `29ee79587b4c80327e7a6532722a7a519a976c52`、既定 Feature。
要求状態と verdict は別軸。ここでの部分 Case の合格は親 Case 全体の受入を意味しない。

## 追加 Case と独立 Oracle

| Case / 要求 | 入力・期待 | 独立 Oracle | 観測 / verdict |
| --- | --- | --- | --- |
| VCSW-FAULT-04-process-pre / Required | child が Pending を disk へ保存してから apply 前で保持。parent が生存確認後 kill。保存済み preimage を再読込して Failed とし再適用しない | journal の生 JSON、保存 snapshot の revision と track 名、bundle 全ファイルの bytes、Live/revision/ID/Undo、再送2回 | 最終実走待ち |
| VCSW-FAULT-04-process-post / Required | terminal journal store を test-only port で失敗させ、CommittedPending の Live を bundle に保存して保持。parent kill 後の postimage は Applied と再照合 | 上と同じ。revision 1、保存 snapshot の remote lead、再送で journal bytes と bundle bytes 不変、Undo 0 | 最終実走待ち |
| VCSW-FAULT-06-process / Required | 別 control thread の merge/apply を Pending 永続化後に保持し、MonitorRtNode を載せた本番 RtRuntime::process を64ブロック実行。解除後 Apply は一度、Undo は一度 | 両 channel の安定区間全 sample を既知の入力 PCM と直接比較（誤差 1e-6 未満）。allocator、処理 frame 数、schedule/input 異常数、gate 未解除かつ worker 未終了を照合 | 最終実走待ち |

再実行は `pwsh -NoProfile -File evidence/vcs-write/rt-process/run.ps1`。
追加2 Case のみなら `-Focused`。同じディレクトリの今回のログを更新するため、履歴を保管する再実行ではディレクトリをコピーしてから行う。
Case と test 名の対応は [recovery test](../../../crates/synvelis-project/tests/vcs_w06_process_recovery.rs) と [RT test](../../../crates/synvelis-player/tests/vcs_w06_rt.rs) を参照する。

## 保証境界と未実施

- process kill は OS の child 強制終了を実行する。電源断・disk write 途中の torn write・OS reboot は NotRun。post Case は terminal store 失敗後の明示的 bundle save を含み、Live だけにある未保存編集の復元を保証しない。
- RT graph は既存 `monitor_rt_rt.rs` と同じ構成を専用 binary に置く。allocator は process 全体を観測するため、control thread の allocation は gate の外へ置く。warmup 8、測定64ブロック、128 frame/block、2 channel。全ブロックの Input 安定区間 `[16,64)` と Playback 安定区間 `[80,128)` を直接照合する。crossfade の詳細波形は今回の Oracle 外。
- この RT Case は実装の本番 process 経路を headless に駆動する OS-L1 である。OS audio callback、同一 ProjectSession の本番接続、実 device、deadline 性能保証は Required / NotRun。固定入力 graph と merge controller は別の所有者であり、製品 wiring の証明へ昇格しない。
- macOS/Linux OS-L1、Windows GUI-L2 は Required / NotRun。この Dispatch の対象外。macOS/Linux GUI-L2、外部 HTTP/SSH・credential は Deferred / NotRun。RCP は再実行せず、過去の Pass を現在 SHA の結果に転記しない。
- #97 の read-only 証拠、W01〜W05 production、RCP 契約、依存設定は変更しない。Git commit Case は追加しない。
- Runtime Verification は実 child kill、disk journal/bundle、独立 PCM、allocator の検証。Formal Verification は NotRun。Test Behavior, Not Implementation 原則により、Receipt だけでなく永続 bytes と PCM を照合する。
- 単独 Worker 指定により swarm、no-comments 別 agent、cross-model trail review は NotRun。deslop は自己確認。docs index は Coordinator が統合時に整備する。
- ローカル検証は変更範囲の検証。統合検証は merge 後の対象 SHA の CI 証拠を Coordinator が確認する。Required NotRun が残るため #760 は未受入であり close しない。
