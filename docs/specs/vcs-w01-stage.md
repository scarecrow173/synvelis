---
id: "SPEC-VCSW01StageContract755"
type: "spec"
status: "draft"
title: "VCS-W01 Stage — 計画と Git index への適用"
created: "2026-12-01"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/755"]
  related: ["docs/specs/vcs-integration.md", "docs/designs/vcs-w01-stage.md"]
  verified-by: ["docs/test-specs/vcs-w01-stage.md"]
---

# VCS-W01 Stage — 計画と Git index への適用

## 範囲

`plan_stage` は明示選択されたパスを非破壊で分類し、`apply_stage` は同じ intent を独立に検証して Git index に適用する。`VcsWriteProvider` は閲覧用の `VcsReadProvider` から独立する。閲覧側に write メソッドを追加しない。

## 要求

- Intent は project scope、明示したパスと役割、期待 index 世代、期待 HEAD、期待 Project revision、承認チケットを保持する。未承認、空の選択、重複、範囲外、不正な形式、期待と観測の不一致は計画を拒否する。
- Receipt は計画、拒否、未対応、取消を区別する。パスの状態は元の選択位置で参照する。`Candidate` は観測できた追跡済み変更であり、実適用可能を意味しない。判定が残る検査は明示する。
- `Planned` は適用許可ではない。Apply は追跡済み通常ファイルの更新・削除と、明示された未追跡・非 ignored の通常ファイル追加を扱う。ignored、範囲外、選択外の変更、ステージ済み変更、競合は index 更新前に拒否する。symlink/reparse point、gitlink、LFS、外部 content filter、判定不能な状態は未対応とする。
- Apply は公開直前に HEAD、index 世代、生 index、選択ファイルと status を再照合する。実 index の置換は一回に限り、選択外の index パスの内容・モード、HEAD、ref、worktree、Project を更新しない。
- 一部の準備が失敗したら `PartiallyStaged` と個別結果を返し、準備済みのパスも公開しない。準備用 Git コマンドが失敗した場合は、HEAD、index、status、選択ファイルを再観測し、外部変更を確認できたときは `ExternalChange`、確認できないときは backend の失敗として fail-closed に分類する。`Staged` は公開されたパスに限る。Receipt に世代、復旧状態、取消を観測した境界を記録し、チケット、パス名、credential、Git の生エラー文は含めない。
- 成功後に応答を失っても、同じ provider に同一 intent を再送し、HEAD と実 index が公開時のままなら再実行せず結果を返す。公開後の取消は、公開を取り消したことを意味しない。

## 後続の受入

再起動をまたぐ ACK gap、電源断時の永続性、全 OS の権限・reparse point・credential matrix、GUI、リモート操作、3 OS の最終受入は対象外。既存の read-only/restore gate を stage の受入に転用しない。
