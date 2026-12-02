---
id: "TEST-VCSCrashRecovery778"
type: "test-spec"
status: "active"
title: "FAULT-04 中断回復のテスト仕様"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/vcs-crash-recovery.md"]
  related: ["docs/designs/vcs-crash-recovery.md"]
---

# FAULT-04 中断回復のテスト仕様

| Case | 検証レベル・要求 | Fixture | 独立 Oracle と期待結果 |
| --- | --- | --- | --- |
| 04-A-RECOVER | OS-L1 / Required | pre-commit に達した Commit 子プロセスを強制終了 | 再試行前に HEAD/ref・index・status・ファイル・object inventory は変化せず、lock/scratch が残る。再試行後は lock/scratch がなく、Git の commit object、parent、tree が承認内容と一致する |
| 04-A-LIVE | OS-L1 / Required | 同じ実子プロセスが pre-commit で待機中 | `try_wait` で引き続き生存を確認。別 provider は `IndexLocked`、lock bytes と scratch 数は不変 |
| 04-A-UNKNOWN | OS-L1 / Required | 空の lock と外部 Git 形式の lock を設置 | `IndexLocked`、lock bytes と Git 状態は不変、scratch は作らない |
| 04-A-ONCE | OS-L1 / Required | 回復に成功した intent をさらに再送 | inventory の差分に承認された commit object が 1 件だけ。再送しても HEAD/ref・index・status・inventory が不変 |
| 04-B-APPLIED | OS-L1 / Required | terminal 書込失敗を注入し、一度適用した状態を保存して bundle と journal を開き直す | Live・revision、Undo、Saved HEAD、Git HEAD/index/status/作業ファイルを直接観測。`Pending` の記録が `Applied` に変わるが、再オープン後の revision と Undo は変わらない |
| 04-B-FAILED | OS-L1 / Required | `Pending` の直後にキャンセルし、terminal 書込を拒否。未適用 bundle と journal を開き直す | terminal 書込の失敗中も `Pending` と Live は不変。書込可能になれば `Failed`、Live・revision・Undo・ID watermark・Saved HEAD は不変 |
| 04-B-ONCE | OS-L1 / Required | `Applied` と `Failed` の確定後に同一 intent を再送 | journal bytes、全 Live、revision、Undo は確定後も変化しない |
| 04-B-AMBIGUOUS | OS-L1 / Required | 選択対象だけは postimage と同じだが、別の値が異なる再オープン状態 | `JournalIndeterminate`、journal bytes・全 Live・revision・Undo は不変 |
| 04-GUI | GUI-L2 / NotApplicable | 回復 UI を変更しない | 対象なし |
| 04-REMOTE | EXT-L3 / Deferred | 実リモート・ネットワーク障害は別検証 | ローカル Git の実測で代替しない |

OS-L1 は Windows、macOS、Linux で別に判定する。準備の Git コマンドは fixture の作成・意図の構築だけに使い、回復処理には使わない。観測結果は[台帳](../../evidence/sv778/ledger.md)を参照する。
