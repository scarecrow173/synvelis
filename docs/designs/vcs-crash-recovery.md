---
id: "DESIGN-VCSCrashRecovery778"
type: "design"
status: "active"
title: "Commit の所有権と Apply の状態照合"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/specs/vcs-crash-recovery.md"]
  related: ["docs/test-specs/vcs-crash-recovery.md"]
---

# Commit の所有権と Apply の状態照合

## Commit のロックと作業ディレクトリ

Commit は worktree の Git 管理ディレクトリ内で `synvelis.commit.guard` を開き、OS の排他ロックを取得する。取得できなければ他の Synvelis Commit が実行中であり、残留物を調べない。このファイルは削除せず、すべての Commit が同じファイルをロックする。排他はプロセスの終了時に OS が解放するため、PID の再利用やプロセス開始時刻の取得可否に依存しない。

排他を取得した Commit は、PID・時刻・連番を含む固有名の scratch を作る。名前を記した `owner` を同じファイルシステム上で `index.lock` へハードリンクし、既存の Git lock は置換しない。フックは scratch の private index を使う。ハードリンク非対応など、互換性ロックを取得できなければ Commit を公開しない。

回復では、通常ファイルの `index.lock` と、同じ名前を記した通常ディレクトリ内の `owner` が一致する場合のみ lock を外す。次に、同じ形式で所有権を確認できた scratch を回収する。scratch だけが残った場合は回収できる。lock だけが残った場合、空の旧形式の lock、外部 Git の lock、読み取れない lock は所有権を確認できないため保存し、`Rejected(IndexLocked)` を返す。旧形式・不完全なマーカーの scratch は触らない。

通常終了でも lock を先に外し、削除に失敗した場合は再照合に必要な scratch を保存する。回復時の unlink 後に他の Git writer が先に取得した lock は、次のハードリンクが上書きせず競合になる。どの経路でも、ref の公開は W02 の既存 CAS だけを通る。プロセス kill 後も別プロセスとして残る hook は管理せず、再試行で同じ scratch 名を使わない。管理ディレクトリ内の lock を任意に削除・置換する外部ツールや電源断は保証範囲外。

`IndexLocked` の場合は、まず実行中の Commit・Git 操作の完了を待って再試行する。残る場合は、別 writer がいないことと lock の由来を利用者が確認してから管理する。所有者不明の lock を Synvelis が自動削除しない。

## Pending の状態遷移

`Pending` と通常の新規 Apply を分離する。回復は記録のキーと intent digest を確認し、信頼済みの固定 Base/Ours/Theirs と範囲から計画を再構築する。未検証の plan JSON やドライバーの投影は入力にしない。計画の選択と対象 fingerprint を確認した後、次の条件でのみ記録を更新する。

| 観測状態 | 確定結果 |
| --- | --- |
| 期待 revision + 1。履歴の直前像、または履歴がなければ固定 Ours に対して決定的な変更をメモリ上で計算し、全 Project が Live と等しい | `Applied`。同じ receipt を以後再生する |
| 期待 revision のまま、全 Live が固定 Ours と等しく、変更計画が空でない | `Failed` (`interrupted-before-apply`)。同じ intent は再実行しない |
| 期待 revision のまま、全 Live が固定 Ours と等しく、変更計画が空 | `Applied` の既存エンベロープで `NoChange` を記録する |
| 履歴も一致する固定像もない、revision 不一致、pinned plan 不明、intent digest 不一致 | `JournalIndeterminate`。Live も記録も変更しない |

ローカルで対象外の編集を行った Project に履歴が残っていれば、直前像から比較できる。履歴を失い、その像を固定 Ours から再構成できなければ停止する。比較は同じ writer 系譜に属する保存済み revision を前提とする。回復では `ProjectController::apply` を呼ばず、対象だけの一致を成功と扱わない。

journal の読込失敗は `JournalUnavailable`。未適用と確定した記録を書けない場合も `JournalUnavailable` とし、既適用と確認して terminal 記録を書けない場合は `CommittedPending` を維持する。共通 `ApplyJournal` の schema と trait は変更しない。従来の `Failed` 理由の再試行動作も変更しない。

Stage、Sync、Merge 計画生成、read-only provider の実装・契約に差分はない。回帰の実行結果は[台帳](../../evidence/sv778/ledger.md)を参照する。
