---
id: "IMPL-VCSW05Resolve759"
type: "impl"
status: "active"
title: "VCS-W05 競合解決の実装記録"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/designs/vcs-w05-resolve.md"]
  related: ["docs/test-specs/vcs-w05-resolve.md"]
---

# VCS-W05 競合解決の実装記録

`synvelis-project::merge` に `resolve_merge` と `apply_resolution` を追加した。W04 の計画計算と VCS-02 の比較を共有し、digest の一致後にだけ差分を使用する。VCS-05 の fingerprint、entity writer、blob preflight、journal を変更せずに再利用した。保存、Git write、UI の変更は含まない。

削除は `Unsupported(Removal)`、構造操作などこの範囲外の書き込みは `Unsupported(WriteSurface)` である。W03 の diverged からの固定 snapshot 選定、GUI/CLI の統合、対象 main SHA の OS-L1 判定は別途行う。

[実行証拠](../../../evidence/sv759/vcs-w05-resolve.md) に結果と未実行範囲を記録する。
