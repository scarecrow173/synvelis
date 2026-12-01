---
id: "IMPL-VCSW04SemanticMerge758"
type: "impl"
status: "active"
title: "VCS-W04 3-way Semantic Merge 実装記録"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/designs/vcs-w04-merge.md"]
  related: ["docs/test-specs/vcs-w04-merge.md"]
---

# VCS-W04 3-way Semantic Merge 実装記録

`synvelis-project::merge` に `MergeInput`、`MergePlan`、`plan_merge` を追加した。diff・snapshot・VCS の実装は変更せず、`ChangeSet` の変更種別と診断を利用する。結果行には属性パスと値 digest の参照を残し、生の差分値は残さない。

[実行証拠](../../../evidence/sv758/vcs-w04-merge.md) に対象・手順・結果を記録する。branch-local NoteId と移動・削除の突合に関する `synvelis#280` は統合時に確認する。W03 の `Diverged` から固定端点を選定する経路と、W05 の競合解消・制御された適用、対象 SHA の OS-L1 最終受入はこの slice に含めない。
