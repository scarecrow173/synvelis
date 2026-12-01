---
id: "DESIGN-VCSW04SemanticMerge758"
type: "design"
status: "active"
title: "VCS-W04 3-way Semantic Merge 設計"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/specs/vcs-w04-merge.md"]
  related: ["docs/designs/vcs-02-semantic-diff-engine-design.md"]
---

# VCS-W04 3-way Semantic Merge 設計

`plan_merge` は読み取り専用の snapshot を借用する。版と Project の整合性を確認した後、Base→Ours と Base→Theirs を `compare_snapshots` で比較する。両側の追加で生じた異種 raw ID 衝突は Base との比較では検出できない。そこで必要なときだけ Ours→Theirs を比較し、`CrossKindId` を採用する。候補に使うのは Base からの二つの差分だけである。

候補は `SemanticObjectRef` で束ねる。重なりの判定には VCS-02 が出したフィールドパスを使用し、親パスと子パスも重なりとする。重なり、削除対編集、作成時の ID 衝突、両側の digest-only 編集を検出したオブジェクトは候補から除く。値参照は元のエンティティを指すため、異なる属性の変更を採用した場合も、その参照を合成済みの置換値として使えない。適用時の参照整合性検証と競合解消は W05 が担う。

比較の `Before` / `After` は、`MergeComparison` が示す二端点に対応する。元の診断を残し、粒度が不足している場合は候補を返さない。たとえば Project ドメインの Render Policy は VCS-02 の投影外であるため、変更を `PartialProjection` として扱う。VCS-01 が plugin state を検証できないことは、不透明な状態そのものを比較できたことを意味しない。

計画 digest は、順序付きの端点 Project ID・内容 digest・二種の版、スコープ、merge/diff 方針版、結果行から算出する。内容の digest と、W05 が照合する完全な provenance pin は区別する。`MergeInput`、`MergePlan`、診断ラッパーの `Debug` は内容を出力しない。計画には差分の生値を含めず、明示的な pin・診断の取得は信頼境界内に限る。

VCS-02 は対象件数を数える前に全 raw ID の索引を作る。そのため W04 は対象外ドメインも含む投影とメタデータ全体を先に計数する。既定値を上限に、入力 8 MiB、JSON の入れ子 128、比較あたり 100,000 entity visit、比較の差分・診断および最終計画の行数 10,000、digest 対象の計画 4 MiB に制限する。いずれかに達して処理を続けられない場合は `BudgetExceeded` を返す。時刻や壁時計タイムアウトで終了条件を決めない。
