---
id: "SPEC-VCSW02LocalCommit756"
type: "spec"
status: "active"
title: "VCS-W02 Local Commit 契約"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/756"]
  related: ["docs/specs/vcs-w01-stage.md", "docs/specs/render-checkpoint.md"]
---

# VCS-W02 Local Commit 契約

`CommitIntent` は、リポジトリと現在のローカルブランチ、固定した staged tree OID と `IndexGeneration`、parent と expected HEAD、author/committer（日時を含む）、本文、承認チケットを指定する。正常な単一親 commit では parent と expected HEAD が同じ OID を指す。初回 commit では両方に `Unborn` を指定する。本文は空白のみ、NUL、64 KiB 超を拒否する。承認は入力全体に対するもので、空のチケットは拒否する。

`IndexGeneration` は `StageReceipt.after_index_generation` から受け取る。W01 の適用が `Unsupported` の間は、既に stage 済みの fixture から同じ世代を観測する。世代は project/blob scope に限られるため、承認したリポジトリ全体の index tree OID も別に照合する。worktree の内容を暗黙に stage しない。

公開は指定ブランチに対する expected-HEAD CAS で行う。競合相手の更新を上書きせず、確認できた競合は `HeadMoved` とする。index が親の tree と等しい場合（初回は空 tree）には `NothingToCommit` を返す。

| 結果 | 意味 |
| --- | --- |
| `Committed` | ref の公開と commit hook の終了を確認済み。commit OID と tree OID は固定参照に使える。 |
| `Rejected` / `NothingToCommit` / `Cancelled` / `Unsupported` | 新しい ref を公開していない。 |
| `HeadMoved` | 指定ブランチまたは tip の不一致を検出した。競合相手の更新は巻き戻さない。 |
| `HookFailed` | 前段 hook の失敗では未公開。`post-commit` の失敗では公開済み OID を返し、成功扱いにはしない。 |
| `UnknownOutcome` | 公開または hook の完了を断定できない。再送前に HEAD と候補の commit object を照合する。 |

同一の commit 内容を再送しても HEAD がその OID なら二重に履歴を作らない。同じ provider が完了 receipt を保持していれば再返却する。再起動後に HEAD だけを確認できた場合、`post-commit` の成否は推定せず `UnknownOutcome` を返す。receipt には hook 名のみを記録し、hook の標準出力・標準エラー、本文、identity、承認チケットは出さない。

[Render Checkpoint](render-checkpoint.md) の `OnCommit` が参照する成功根拠は `Committed` に限る。Stage 適用、remote 操作、merge/amend、署名、GUI、Stage→Commit E2E、実クラッシュ復旧はこの実装 slice の対象外とする。
