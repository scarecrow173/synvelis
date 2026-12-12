---
id: "TEST-VCSWriteFaultMatrix760"
type: "test-spec"
status: "active"
title: "VCS write fault matrix の再実行"
created: "2026-12-04"
updated: "2026-12-12"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/vcs-write-fault-matrix.md"]
  related: ["docs/designs/vcs-write-fault-matrix.md"]
---

# VCS write fault matrix の再実行

## 先行 push/commit 中断 slice

最終 Case 一覧と独立 Oracle は [既存の W06 一覧](vcs-w06-integration.md) と [今回の台帳](../../evidence/vcs-write/ledger.md) を使う。追加の境界は次のとおり。

| Case | テスト名 | 入力と期待 |
| --- | --- | --- |
| VCSW-FAULT-02-A | `vcsw_fault_02_ack_gap_rechecks_without_double_push` | 公開後に cancel。UnknownOutcome、RemoteAtTarget、再試行 UpToDate、受信 1 回。 |
| VCSW-FAULT-02-B | `vcsw_fault_02_cancel_before_publication_reconciles_expected` | pre-receive 待機中に cancel。UnknownOutcome、RemoteAtExpected、remote ref/object と local 状態は不変。 |
| VCSW-FAULT-02-C | `vcsw_fault_02_deadline_rechecks_without_double_push` | 公開後に cancel せず待機。60 秒 deadline 後に A と同じ再照合・重複防止を要求。 |
| VCSW-FAULT-03 commit 公開前 | `vcsw_fault_03_cancel_during_prepublication_hooks` | SHA-1/SHA-256 × 三つの pre-publication hook で計 6 入力。Cancelled、CLI HEAD/index/object/file 不変、lock/scratch なし。再試行と再送後も commit/hook は一度だけ。 |
| VCSW-FAULT-03 commit 公開後 | `vcsw_fault_03_cancel_after_commit_publication` | SHA-1/SHA-256 の post-commit 待機中に cancel。初回 UnknownOutcome、元 provider の再送 Committed、fresh provider の再送 UnknownOutcome。CLI parent/tree/blob、単一 commit、hook 一度だけを確認。 |

`mise run test-vcs-write` は通常の library W06 Case を実行する。`mise run test-vcs-write-timeout` は明示的に ignore された長時間 Case C のみを実行する。通常の package test が C を実行しないことを台帳と PR に残す。既存 Daily Full CI でこの opt-in task が実行されたとは扱わない。

`mise run test synvelis-library`、`mise run check synvelis-library`、`mise run lint synvelis-library`、`mise run fmt-check`、`mise exec -- prek run --all-files` も実行する。Windows の全体 fmt がコマンド長制限で失敗する場合は、`mise exec -- cargo fmt -p synvelis-library -- --check` を補助証拠として残す。

RT Case と production を変更していないため、この slice では `test-rt` を再実行しない。macOS/Linux OS-L1、GUI-L2、EXT-L3、merge/apply/RCP は本 slice では NotRun とし、旧台帳の結果を現在の SHA の Pass に転記しない。

commit 中断追加後の全コマンドは `pwsh -NoProfile -File evidence/vcs-write/run-checks.ps1 -EvidenceDirectory evidence/vcs-write/commit-cancel` で再実行する。[追加台帳](../../evidence/vcs-write/commit-cancel/ledger.md) と同ディレクトリの checks.json に対象 SHA と実測結果を残す。旧ログを上書きしない。

## 同一 SHA の統合証拠

上記の NotRun は commit 中断 slice の履歴であり、後続の結果で書き換えない。最新の統合実走は [統合台帳](../../evidence/vcs-write/integration/ledger.md) を参照する。

`pwsh -NoProfile -File evidence/vcs-write/integration/run.ps1` は既存の `vcs_w01_stage_apply`（library）、`vcs_w06_merge_faults`（project）、`vcs_w06_composition`（workspace）を package 限定 mise task で実行し、完全ログと integration-checks.json を保存する。結果が一つでも非零なら exit 1。RT 補助試験は composition に含まれるが、RT Case の追加・変更はなく、全 workspace の `test-rt` は今回の必須再実行に含めない。

library の通常検証と deadline Case は `pwsh -NoProfile -File evidence/vcs-write/run-checks.ps1 -EvidenceDirectory evidence/vcs-write/integration` で保存する。両 runner は先行 slice の証拠を保持し、再実行時には integration ディレクトリの記録を更新する。統合台帳には二つの JSON の対象 SHA を明記し、実走していない Case を Pass へ昇格させない。台帳と検証対象の整合、観測行、canary、リンクは `pwsh -NoProfile -File evidence/vcs-write/integration/audit.ps1` で確認する。

## RT process と Apply process kill の追加 Case

Pending 永続化後の実 child kill（保存済み pre/postimage）と、本番 RtRuntime::process を headless で駆動する PCM/no-alloc Case を追加した。独立 Oracle・再実行方法・未保証範囲は [追加台帳](../../evidence/vcs-write/rt-process/ledger.md) を参照する。既存統合台帳は当時の証拠として保持する。

## 製品 RT/session 接続の調査 slice

2026-12-04 の調査では、既存 RT process evidence が別所有者の headless 構成に留まる理由を、製品 composition の所有関係まで追った。結論と次の実装単位は [production RT/session 台帳](../../evidence/vcs-write/production-rt-session/ledger.md) に記録する。

この slice は製品コードを変更しない。`VCSW-FAULT-06-PROD-HEADLESS` と `VCSW-FAULT-06-OS-AUDIO` は Required / NotRun のままとし、既存の `vcs_w06_rt`、write/merge、read-only evidence の結果をこれらの Caseへ転用しない。OS audio device を接続する EXT-L3 は、この slice では実行しない。

## session merge seam slice

2026-12-04 の S2 では、merge resolution を session の単一 writer 経由で適用する seam を追加し、headless composition の merge 適用をその seam へ移す。最終 Case 一覧は [W06 一覧](vcs-w06-integration.md) の `VCSW-S2-SESSION-MERGE-SEAM` を参照する。独立 Oracle は outcome 分類だけでなく、Live project、revision、Undo、journal state/effects、`EnginePort` の notification counter/last revision を別々に観測する。

`mise run test synvelis-workspace --test vcs_w06_session_merge -- -- --nocapture` と `mise run test synvelis-workspace --test vcs_w06_composition -- -- --nocapture` がこの slice の直接回帰である。既存 W01〜W05 の低水準 Git/merge/journal 契約は変えず、`vcs_w06_merge_faults`・`vcs_w06_process_recovery`・`test-vcs-write`・`test-vcs-write-timeout` を再実行する。

この slice は RT ownership split、app adapter 分割、production headless integration、OS audio/EXT-L3 を実装しない。`VCSW-FAULT-06-PROD-HEADLESS` と `VCSW-FAULT-06-OS-AUDIO` は Required / NotRun のままとし、session seam の headless Pass をそれらへ転用しない。macOS/Linux OS-L1、GUI-L2、EXT-L3 はこの Windows ローカル検証では NotRun であり、merge 後の対象 SHA の CI 証拠で確認する。

## player RT ownership split slice

2026-12-04 の S1 では、`synvelis-player::RoutingEngine` から callback 用 `RoutingRt` を一度だけ move する公開 seam を追加する。最終 Case は [W06 一覧](vcs-w06-integration.md) の `VCSW-S1-PLAYER-RT-SPLIT` を参照する。直接回帰は `mise run test synvelis-player --test vcs_w06_rt_split -- -- --nocapture`、既存の弱めない回帰は `mise run test synvelis-player --test vcs_w06_rt -- -- --nocapture` と `mise run test-rt` である。

この slice は production session/app integration、OS audio、EXT-L3、GUI を実装しない。`VCSW-FAULT-06-PROD-HEADLESS` と `VCSW-FAULT-06-OS-AUDIO` は Required / NotRun のままとし、player split の headless Pass をそれらへ転用しない。macOS/Linux OS-L1 と GUI-L2 はこの Windows ローカル検証では NotRun であり、merge 後の対象 SHA の CI 証拠で確認する。実行記録は [player RT ownership split 台帳](../../evidence/vcs-write/player-rt-ownership-split/ledger.md) に残す。

## app adapter RT split slice

2026-12-04 の S3 では、`synvelis-app` の session adapter を非 RT control half と callback owner half へ分解する。`compose_split_routing_engine` は control halfを session の `EnginePort` として attach し、callback halfは S1 `RoutingRt` だけを所有する。最終 Case は [W06 一覧](vcs-w06-integration.md) の `VCSW-S3-APP-ADAPTER-RT-SPLIT` を参照する。直接回帰は `mise run test synvelis-app --test vcs_w06_app_rt_split -- -- --nocapture`、既存の session adapter 回帰は `mise run test synvelis-app --test sf03_session_engine -- -- --nocapture`、player split 回帰は `mise run test synvelis-player --test vcs_w06_rt_split -- -- --nocapture` と `mise run test-rt` である。

この slice は production write/merge integration、OS audio、EXT-L3、GUI を実装しない。`VCSW-FAULT-06-PROD-HEADLESS` と `VCSW-FAULT-06-OS-AUDIO` は Required / NotRun のままとし、app adapter split の headless Pass をそれらへ転用しない。macOS/Linux OS-L1 と GUI-L2 はこの Windows ローカル検証では NotRun であり、merge 後の対象 SHA の CI 証拠で確認する。実行記録は [app adapter RT split 台帳](../../evidence/vcs-write/app-adapter-rt-split/ledger.md) に残す。

## production headless RT integration slice

2026-12-04 の S4 では、S2 の session merge seam と S3 の app adapter split を同一 production `ProjectSession` へ接続し、`VCSW-FAULT-06-PROD-HEADLESS` を Windows OS-L1 headless で実走する。最終 Case は [W06 一覧](vcs-w06-integration.md) の同 Case を参照する。直接回帰は `mise run test synvelis-app --test vcs_w06_prod_headless_rt -- -- --nocapture` である。

独立 Oracle は fixture sample law との PCM 一致、72 block / 18432 frame、journal `Pending` 保持中の 64 measured block、callback 測定窓の allocator 差分 0、write/callback worker join、journal `Applied`、merge 後 Live=`theirs` / revision 5→6 / Undo=`ours`→revision 7 である。RT thread へ渡す所有物は `SessionRoutingCallback` のみであり、Project/session/merge/journal/mutex/blocking I/O は渡さない。

この slice は OS audio device、EXT-L3、GUI、3OS、external input feed を実装しない。`VCSW-FAULT-06-OS-AUDIO` は Required / NotRun のままとし、headless Pass を転用しない。input boundary / `input_writer` oracle は external input feed を持つ production graph を構成できないため NotRun のままである（不足 seam は #954 と [production seam 台帳](../../evidence/vcs-write/production-seams/ledger.md) を参照）。macOS/Linux OS-L1 と GUI-L2 はこの Windows ローカル検証では NotRun であり、merge 後の対象 SHA の CI 証拠で確認する。実行記録は [production headless integration 台帳](../../evidence/vcs-write/prod-headless-integration/ledger.md) に残す。

## 最終統合 matrix

現行 HEAD の Windows lane を一つの SHA に揃えた再実行は [final matrix 台帳](../../evidence/vcs-write/final-matrix/ledger.md) に記録する。`pwsh -NoProfile -File evidence/vcs-write/final-matrix/run.ps1` は本書に列挙した write/merge、fault、RT、RCP の実行可能 lane に加え、2026-12-11 再検証で追加した production commit surface（`vcs_w06_commit_render` + `synvelis-cli`）と production input boundary（`vcs_w06_input_prod_rt`）の lane、および影響 package の `check` / `lint` / `test` を再実行する。`audit.ps1` は観測行、credential canary、ローカルリンク、検証対象コード不変を確認する。過去の slice 台帳は履歴として保持し、final matrix の verdict に転記しない。

## Apply torn write slice

2026-12-12 の torn write slice では、`VCSW-FAULT-04` の journal record と bundle store が中断 publish 後に残し得る disk state（temp leftover・torn final・orphan snapshot・intent digest 不一致の foreign record）を `synvelis-project` の `vcs_w06_torn_write` で検査する。最終 Case は [W06 一覧](vcs-w06-integration.md) の `VCSW-FAULT-04-TORN-JOURNAL` / `VCSW-FAULT-04-TORN-BUNDLE` を参照する。

直接回帰は `mise run test synvelis-project --test vcs_w06_torn_write -- -- --nocapture` である。同一 SHA で関連 lane の `mise run test synvelis-project --test vcs_w06_merge_faults -- -- --nocapture`、`mise run test synvelis-project --test vcs_w06_process_recovery -- -- --nocapture`、opt-in の `mise run test-project-real-fs`、影響 package の `check` / `lint` / `test`、`fmt-check`（Windows コマンド長制限時は package fmt を補助証拠）を再実行する。RT・production コードは変更しないため `test-rt` は再実行しない。

この slice は真の電源断（dirty page 喪失）を対象にしない。process kill による中断は `vcs_w06_process_recovery`（journal）と `test-project-real-fs`（bundle、SV84-REAL-01..03）が担当し、disk-state 注入は本 slice が担当する。final matrix の `Apply の電源断・torn write` lane の verdict は本 slice では変更せず、次回 final matrix 再実行で統合判定する。実行記録は [torn write 台帳](../../evidence/vcs-write/torn-write/ledger.md) に残す。
