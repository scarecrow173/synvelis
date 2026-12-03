---
id: "TEST-VCSWriteFaultMatrix760"
type: "test-spec"
status: "active"
title: "VCS write fault matrix の再実行"
created: "2026-12-04"
updated: "2026-12-04"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/vcs-write-fault-matrix.md"]
  related: ["docs/designs/vcs-write-fault-matrix.md"]
---

# VCS write fault matrix の再実行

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
