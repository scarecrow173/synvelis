# CTL-02 動的変更と PCM 拒否の実装記録

`composition.rs` の restore は既存の state capture と同じ generation/handle 検査を使う。停止、状態復元、通知 drain、surface の再列挙、再開を同じ接続で行い、失敗時は再開しない。`host.rs`、`routing_engine.rs`、`mise.toml` は変更しない。

`routing_control.rs` は scan 前に publication を同期し、authority の変更に合わせて対象 processor の待機書き込みを破棄する。`dispatch.rs` は新規 binding 用の raw ID 所有権と、拒否判定用の過去 token を分ける。

`ctl_02.rs` は scan 失敗時の `Invalidated`、待機キュー、旧 target の拒否を検証する。`pc_c4_l1_typed_rejects.rs` は fixture だけで RFDP state を組み立てる。`common/tim03_l1.rs` では既存の定数ステレオ入力を保ったまま、左右で別のインスタンスを判別できる入力を追加した。

Ruviform pin は Coordinator の承認に従い `Cargo.lock` のみ scoped 更新した。upstream の証跡は consumer の結果に転用していない。結果と未実施の範囲は [証跡](../../../evidence/sv122/dynamic-param-mutation.md) を参照。
