---
id: "TEST-VCSW02LocalCommit756"
type: "test-spec"
status: "active"
title: "VCS-W02 Local Commit Headless 検証"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/vcs-w02-commit.md"]
---

# VCS-W02 Local Commit Headless 検証

実 Git の temp worktree を使う。fixture が index を用意し、write provider は stage しない。判定には receipt だけでなく、別の Git プロセスによる object、HEAD、refs と、ファイルシステムから読み出した生 index、worktree ファイルを用いる。

| Case | 入力または故障注入 | 独立 oracle |
| --- | --- | --- |
| `VCSW-COMMIT-01` | 変更済み index と異なる worktree、SHA-256 unborn | Git が読む親・tree・identity・本文、commit object 数、index/worktree のバイト比較 |
| `VCSW-COMMIT-02` | `commit-msg` hook が先に tip を更新、または同じ OID の別ブランチへ HEAD を切替 | `HeadMoved`。競合相手の HEAD と ref を保持し、index/worktree は不変 |
| `VCSW-COMMIT-03` | 前段 3 種の hook が標準出力と標準エラーに値を出して失敗。別 fixture では公開後に失敗 | 前段失敗では HEAD/refs/index/worktree/commit object 集合が不変。後段失敗では公開済み OID を保持し、成功 receipt を返さない |
| `VCSW-COMMIT-04` | ACK を失ったものとして同じ intent を再送 | 同じ receipt、ref/object/index/worktree が不変、post hook の記録は 1 件 |
| `VCSW-COMMIT-05` | Git ref transaction の prepared hook 内で停止し、取消後に再開 | `UnknownOutcome`。新規 provider が同じ OID を再照合し、ref/object/index/worktree が不変 |
| `VCSW-COMMIT-06` | 親と同じ index、未 stage の変更あり。別試行は事前取消 | `NothingToCommit` または `Cancelled`。HEAD/refs/index/worktree/object 集合が不変 |

補助ケースでは、scope 外だけで変更された index と承認の欠落を拒否する。hook が一時 index またはメッセージを変更しても、live index/worktree/HEAD は不変とする。合成秘密が intent/receipt の `Debug` に現れないことを検証する。

`mise run test synvelis-project` と `mise run test synvelis-library` を正規入口とする。各 OS で実 Git fixture の実行を必須とし、Windows のローカル結果と、マージ対象 SHA における Windows/macOS/Linux の OS-L1 最終判定は区別する。取消ケースはプロセスの強制終了やファイルシステムのクラッシュ耐性を検証しない。
