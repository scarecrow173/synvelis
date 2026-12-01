---
id: "IMPL-VCSW02LocalCommit756"
type: "impl"
status: "active"
title: "VCS-W02 Local Commit 実装記録"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/designs/vcs-w02-commit.md"]
  related: ["docs/test-specs/vcs-w02-commit.md"]
---

# VCS-W02 Local Commit 実装記録

W01 で合流した `StageReceipt` と `IndexGeneration` は、scoped index の観測を表す。リポジトリ全体を記録する commit では scope 外の stage も含まれるため、scope 世代だけでは承認時の入力に固定できない。W02 は whole-index tree OID を契約に追加し、両方が一致する場合だけ公開に進む。

`synvelis-project/src/vcs/commit.rs` が intent の検証と redaction、`synvelis-library/src/git/commit.rs` が一時 index、hook、object、ref の操作を担当する。公開の判定はブランチの CAS に集約し、後段 hook の失敗を前段拒否と混同しない。read port、`apply_stage`、関連する Render Checkpoint の仕様は変更しない。

実装結果とコマンドは [実行証拠](../../../evidence/sv756/vcs-w02-commit.md) を参照。Stage→Commit E2E、実クラッシュ時の永続復旧、マージ対象 SHA の 3 OS における OS-L1 最終受入は後続へ残す。
