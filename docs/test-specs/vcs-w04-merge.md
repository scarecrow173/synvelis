---
id: "TEST-VCSW04SemanticMerge758"
type: "test-spec"
status: "active"
title: "VCS-W04 3-way Semantic Merge テスト仕様"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/vcs-w04-merge.md"]
  related: ["docs/designs/vcs-w04-merge.md"]
---

# VCS-W04 3-way Semantic Merge テスト仕様

`mise run test synvelis-project --test vcs_w04_merge_contract` を実行する。fixture は VCS-01 の capture API と VCS-02 の合成 manifest パターンを使う。oracle は差分エンジンを再実行して答えとせず、既知の ID、変更種別、候補の出所、競合種別、処理前後の状態を比較する。

| ID | 入力と判定 |
| --- | --- |
| VCSW-MERGE-01 | 別 Track の編集および同一 Track の名前変更・並べ替えが候補になる。対象外の変更は候補に入らず、空スコープは `Unknown`。 |
| VCSW-MERGE-02 | 同一属性への編集が、両側の変更先の一致にかかわらず `BothModified`。 |
| VCSW-MERGE-03 | 両方向の削除対編集が `DeleteVsModify`。共通削除は候補一件。 |
| VCSW-MERGE-04 | 同種 ID の両側新規作成、異種 raw ID 衝突、別 Project が `AmbiguousIdentity`。 |
| VCSW-MERGE-05 | 同じ内容 digest でも未検証 opaque state は `OpaquePluginState`。 |
| VCSW-MERGE-06 | asset 欠落は `MissingAsset`。取得可否不明のみなら `Unknown`。両側の digest-only SMF 編集は `UnknownChange`。 |
| VCSW-MERGE-07 | schema 不一致、projection 版不一致、移行由来の投影と投影外の Render Policy 変更は候補にならない。 |
| VCSW-MERGE-08 | 再計算で結果・digest が一致し、端点順序を変えると digest が変わる。snapshot の pin と Project 投影、live controller の状態は変わらない。入力、入れ子、entity、行数、計画バイトの上限超過で計画を返さない。 |

本 harness は headless とし、実 Git repository・OS GUI・plugin host は起動しない。Git 書き込み経路の不在は planner が port や OS handle を受け取らない境界で確認する。Windows/macOS/Linux の対象 SHA の最終 OS-L1 判定は既存 Full CI の実測を必要とする。
