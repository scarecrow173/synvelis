# TIM-02 PPQN × SMF app cross-chain 実装記録

## 変更前の診断

- `tim_02_ppqn_smf.rs` と [project 層 test spec](../../test-specs/tim-02-ppqn-smf-cross-golden.md)
  は、project PPQN の再投影から `smf_documents` と `midi_sources` を除外し、
  clip の `source_region` を維持することを検証する。保存先は `InMemoryStore` であり、app op は通らない。
- `tim02_smf_app.rs` は SMF の op、型付きエラー、CAS、mutation gate、
  read-only export と capabilities を検証する。`tim01_ppqn_app.rs` は
  PPQN 変更と実 bundle 保存・再読込を検証するが、SMF がある状態での組合せは検証していない。
- `service.rs` は op 名で `SynvelisApp` に dispatch する。`binding.rs` は
  同じ op 名と JSON をキューに積むだけで、PPQN や SMF の値を解釈しない。
- `app.rs` は wire 形式、セッション固有の mutation gate とファイル I/O を担当する。
  `project_set_ppqn` は CAS と再投影を project 層に委ね、拒否を `invalid_params` に変換する。
  `project_import_smf` は parse した document を `ImportMidiSmf` で適用する。
  `project_export_smf` は省略値を source provenance から選び、project を変更せず bytes を書く。

## 検証への接続

不足しているのは既存契約の組合せを検証する app fixture である。
`tim02_ppqn_smf_app.rs` は実サービスを共有し、clip の追加だけを `app_mut()`
で設定する。以降は文字列 op の応答、実 bundle、出力ファイルと同一 live project で照合する。

既存 app op で契約を満たせたため、`app.rs`、`service.rs`、`binding.rs` や
project/player 層は変更しない。再投影の適用、Exact の原子的拒否、
保存・復元後の source equality、明示／既定 export の bytes/report と
再 import の document・note tuple を検証した。

コマンドの結果は [証跡](../../../evidence/sv126/tim02-ppqn-smf-app-cross.md) に記録する。
実 OS MIDI、GUI、Plugin ABI、AudioLens f64、対象 SHA の 3 OS CI、
製品受入は別 gate に残す。docs index は統合時に整備する。
