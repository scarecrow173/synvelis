---
id: "TSPEC-VCSW01StageContract755"
type: "test-spec"
status: "draft"
title: "VCS-W01 Stage Plan — Git fixture 検証"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/755"]
  verifies: ["docs/specs/vcs-w01-stage.md"]
---

# VCS-W01 Stage Plan — Git fixture 検証

## Rules

`synvelis-project` の契約テストは Git を使わず、承認、選択、revision、世代トークン、HEAD の形式とパス検証を確認する。`synvelis-library` の計画テストは既存 fixture helper で一時 Git repository を作る。`git` がない場合は既存 VCS-03 と同じく fixture を必須とし、実行できない case の判定を Pass にしない。

## Examples

各接尾辞は `VCSW-STAGE-PLAN-` を前置して証拠に記録する。実行結果は[証拠台帳](../../evidence/sv755/vcs-w01-stage-plan.md)を参照。

| 接尾辞 | 期待結果 |
| --- | --- |
| `TRACKED` / `REPLAY` | 追跡済み変更は `Planned` / `Candidate`。再計画で receipt が一致 |
| `APPLY-UNSUPPORTED` | write 呼び出しは `Unsupported`、適用後世代なし |
| `UNAPPROVED` / `CANCEL` | 空の承認を拒否。取消は初回観測より前の境界で記録 |
| `MISSING-UNTRACKED-REDACTION` | 欠落と untracked を区別して拒否し、変更なしは `Skipped`。合成チケット・パスは receipt に出さない |
| `CONFLICT` / `GITLINK` | 競合を拒否し、index の gitlink は未対応とする |
| `DIRTY` / `STALE-INDEX` / `STALE-HEAD` | 選択外変更、古い index または HEAD を拒否 |
| `UNRESOLVED-HEAD` | 未解決 HEAD を確定済みの unborn と扱わない |

## Guarantees

全 Git case で呼び出し直前と直後の `git rev-parse`、index 世代、`git status --porcelain`、生 index バイトを比較する。fixture setup の stage や commit は比較区間の外で行う。拒否の Pass はエラーを正しく返したことを示し、stage 成功を示さない。

## Non-goals

実適用の `VCSW-STAGE-01`〜`VCSW-STAGE-06`、中途失敗の復旧、apply 中の取消、ACK gap を含む永続冪等性、外部 writer との原子的 CAS、実権限/LFS/ignore matrix、remote credential、3 OS の最終受入は未検証。
