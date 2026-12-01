---
id: "TEST-VCSW05Resolve759"
type: "test-spec"
status: "active"
title: "VCS-W05 競合解決のテスト仕様"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/vcs-w05-resolve.md"]
  related: ["docs/designs/vcs-w05-resolve.md"]
---

# VCS-W05 競合解決のテスト仕様

`mise run test synvelis-project --test vcs_w05_resolve_contract` で実装の headless 契約を検証する。W04 の fixture を共有し、結果は差分エンジンの再計算ではなく、既知の値を入れた Project、実際の Undo、journal、永続ストア、Git のメタデータとファイルのバイト列で判定する。

| ID | 入力と判定 |
| --- | --- |
| VCSW-RESOLVE-01 | 四種類の選択と独立した候補を適用。別属性が失われず、Undo 一回で戻る。生値は Debug / receipt に出ない。 |
| VCSW-RESOLVE-02 | 古い期待 Revision では、Live、ID 位置、履歴は不変。 |
| VCSW-RESOLVE-03 | fingerprint の改変、同じ Revision での対象差、digest に対する端点順序の改変、同じ digest での取得元の差を拒否する。 |
| VCSW-RESOLVE-04 | 未選択、未知の競合番号、未承認、cancel、未確定の同一性では適用しない。削除が必要な決定では別の候補も適用しない。削除しない選択は適用できる。 |
| VCSW-RESOLVE-05 | Applied 記録の書き込み失敗後も再送で二重適用しない。Undo 履歴を失った状態は indeterminate。実効差分のない選択の再送でも Revision と Undo は増えない。 |
| VCSW-RESOLVE-06 | 先行する有効な書き込みの後に無効な Manual 値を与え、全変更を破棄する。blob が欠落した場合も ID を消費せず、後の成功した再送でだけ適用する。 |
| 保存・複数ビュー・untouched | 二つの read-only query が一つの writer の結果を参照する。明示保存前には保存済み状態が変わらず、明示保存後に reload で結果が再現する。起点の Git HEAD、index、worktree と対象外 asset が不変。 |

検証の保証種別は Example Tested とする。GUI の複数 Window、engine/RT、Git プロバイダとの接続、任意の仮想クラッシュ点、および履歴を失った場合の自動復旧はこのテストの対象外。GUI-L2 は `NotRun` とする。
