---
id: "SPEC-VCSW04SemanticMerge758"
type: "spec"
status: "active"
title: "VCS-W04 3-way Semantic Merge 契約"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/758"]
  related: ["docs/specs/vcs-02-semantic-diff-changeset.md", "docs/specs/vcs-w03-sync.md"]
---

# VCS-W04 3-way Semantic Merge 契約

`MergeInput` は Base / Ours / Theirs の固定 `ImmutableSnapshot` と、比較対象のドメインを参照する。共通祖先の選定は呼び出し側が行う。入力の解決と移行は VCS-01、オブジェクトの同一性と変更種別の判定は [VCS-02](vcs-02-semantic-diff-changeset.md) の契約に従う。スコープに指定しなかったドメインはマージしない。

`MergePlan` は Base に対する候補、型付き競合、出所付きの `ComparisonIssue` を返す。`Clean` は指定スコープ内に競合も未確定事項もないこと、`Conflicted` は分類済みの競合があること、`Unknown` は競合に分類できない未確定事項があることを示す。`Clean` は全ドメインの一致や適用可能性を保証しない。空のスコープは `Unknown` とする。

| 観測 | 計画 |
| --- | --- |
| 一方だけの変更、または両側で変更対象・属性が重ならない | 元の変更種別と値 digest を保つ候補 |
| 同じ Base オブジェクトを両側で削除 | 削除候補を一件 |
| 同じ属性を両側で変更 | `BothModified`。一致する変更先も自動解決しない |
| 一方で削除、他方で編集 | `DeleteVsModify` |
| 別 Project、VCS-02 の曖昧な突合、または両側で同じ ID を新規発行 | `AmbiguousIdentity` |
| Opaque plugin state が欠落・未検証 | `OpaquePluginState` |
| Asset が欠落 / 取得可否が未確定 | 欠落は `MissingAsset`、未確定は `ComparisonIssue::UnresolvedSource` |
| Schema が不一致 / 投影が不整合・不完全 | `SchemaMismatch` / `UnsupportedProjection` |
| 両側に編集があるが属性を比較できない | `UnknownChange` |

[VCS 統合契約](vcs-integration.md) の「作成 lineage が曖昧な場合は `AmbiguousIdentity` で失敗する」に従い、同じ ID や値 digest だけで独立した作成を同一視しない。LWW、テキスト diff、別 ID の推定による置換にフォールバックしない。未確定な比較領域がある場合は、依存の独立性を証明できないため候補を返さない。この計画は [Creative Branch](creative-branch.md) の Adopt とは別の操作である。

計算は純粋・非 RT・決定的であり、Project、Git index、worktree、HEAD の読み書きを行わない（入力の読み取り専用 Project 投影を除く）。予算超過では部分計画を返さない。W02/W03 の intent は消費せず、W05 の解消・適用・Undo・receipt、Git merge commit、UI は対象外とする。
