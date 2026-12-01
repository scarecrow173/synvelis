---
id: "SPEC-VCSW01StageContract755"
type: "spec"
status: "draft"
title: "VCS-W01 Stage Plan — 非破壊の書き込み契約"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/755"]
  related: ["docs/specs/vcs-integration.md", "docs/designs/vcs-w01-stage.md"]
  verified-by: ["docs/test-specs/vcs-w01-stage.md"]
---

# VCS-W01 Stage Plan — 非破壊の書き込み契約

## 範囲

利用者が明示したファイルについて、現在の Git 観測から stage の候補を分類する。`VcsWriteProvider` は閲覧用の `VcsReadProvider` から独立する。閲覧側に write メソッドを追加しない。計画で index、HEAD、worktree、Project を変更しない。

## 要求

- Intent は project scope、明示したパスと役割、期待 index 世代、期待 HEAD、期待 Project revision、承認チケットを保持する。未承認、空の選択、重複、範囲外、不正な形式、期待と観測の不一致は計画を拒否する。
- Receipt は計画、拒否、未対応、取消を区別する。パスの状態は元の選択位置で参照する。`Candidate` は観測できた追跡済み変更であり、実適用可能を意味しない。判定が残る検査は明示する。
- `Planned` を `Staged` として扱わない。`apply_stage` は `Unsupported` を返す。stage の効果を持たないため、適用後の世代や復旧成功を報告しない。
- 取消を観測した境界を記録する。結果はチケット、パス名、Git の生のエラー文を含めない。同じ状態で同じ intent を計画し直しても、効果は発生しない。

## 後続の受入

実 index 更新、部分失敗時の復旧、永続 journal と ACK gap 再送、適用直前の競合防止、3 OS の最終受入は対象外。既存の read-only/restore gate を stage の受入に転用しない。
