# CTL-02 動的パラメータ変更の実装手順

この記録は既存リポジトリ形式でのスライス手順である。実装契約は [設計](../designs/ctl-02-dynamic-param-mutation.md) を参照。

1. 承認済みの `Cargo.lock` 更新で Ruviform の単一 Git source を `c6d87d19` に揃え、`sync-ui-deps` と `check-ruviform-rev` を実行する。
2. `routing_control.rs` で scan 前の publication 同期を行い、`dispatch.rs` で旧 token を保持したまま raw ID の所有権を解放する。failed scan の回帰を `ctl_02.rs` に追加する。
3. `composition.rs` に非 RT の状態復元操作を置く。`pc_c4_l1_typed_rejects.rs` に両 ABI の同一インスタンス試験を追加し、独立した PCM 入力を共通 helper で生成する。
4. [検証仕様](../test-specs/ctl-02-dynamic-param-mutation.md) に従い検証し、ローカル結果と統合ゲートを分けて記録する。

失敗時に旧 authority を残すことが主なリスクとなる。既存の同一グラフ世代で failed scan を挟む回帰で検出する。この変更に永続データ移行はない。変更取り消し時は code と lockfile を戻し、戻した lockfile の vendor を再同期する。
