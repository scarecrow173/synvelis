# CTL-02 host snapshot consumer 検証

## 対象

- Windows x86_64 (`x86_64-pc-windows-msvc`)、Rust `1.99.1`。
- Synvelis base: `66da6e3d61f9239e725fd046cb677dfc5b2c49d0`。検証対象の実装 HEAD: `d317ce673eac0d42984cb83cd2c43247c909450c`。
- Ruviform resolved SHA: `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`。lockfile 更新なし。
- production `compose_routing_engine_with_out_of_process` と Synvelis L1 子ランナーで、実 fixture DLL を各 ABI adapter がロードする。

| ABI | `test_gain` descriptor | `test_dynamic_params` descriptor | fixture SHA-256 |
|---|---|---|---|
| VST3 | `218a4f6d7c3b059ef1a24c68b9d37e51` | `e5b3703280951448ab394234cf078d0c` | `301a725bfb42d16c3a3570a8ea78aca4ee46d532afc13f21150d70b84c4772c2` |
| CLAP | `org.ruviform-test.clap-test-gain` | `org.ruviform-test.clap-test-dynamic-params` | `b0e9db10a15a8aecbf2cb88653b2db57fdcd4226bc1cff2fc92519d794329a10` |

## 実行結果

| コマンド | Exit | 判定 |
|---|---:|---|
| `mise run test-pc-c4-l1` | 0 | Pass：real ABI binding、typed rejects、RT contract 各 2 テスト。個別の lifecycle 制約は下表。 |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass |
| `mise run test synvelis-player` | 0 | Pass：初回は `ctl_02` の拒否分類で exit 101。token を保存したまま既存の `Lowering` 分類に修正し、再実行で成功。 |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass |
| `mise run test synvelis-app` | 0 | Pass |
| `mise run test-tim03-l1` | 0 | Pass |
| `mise run test-rt` | 0 | Pass：workspace の `rt_` 検査 |
| `mise run fmt-check` | 1 | Blocked：Windows `os error 206`。変更対象の `rustfmt --edition 2024 --check` は補助検証として exit 0。 |
| `mise run check-ruviform-rev` | 1 | Fail：既存 UI vendor REV `20a24a66ee90f4d462224391e78c10c93f4f31ba` が lockfile の `4ad7e1e1…` と不一致。lease 外のため同期していない。 |

## ケース別の期待と観測

| ケース | 期待 | VST3 | CLAP |
|---|---|---|---|
| `test_gain` 初回／query | `1/1` が不変、全 2 行を照合 | Pass | Pass |
| `test_gain` 明示的再走査 | 同一レイアウトなら `1/2` | Pass：`1/2` | Blocked：`PluginFailed`、query は `1/1` を保持 |
| `test_dynamic_params` 初回 | ID 0/1、`1/1` | Pass | Pass |
| `test_dynamic_params` 明示的再走査 | 同一レイアウトなら `1/2` | Pass：`1/2` | Blocked：`PluginFailed`、surface は `1/1` を保持 |
| readonly | `param_readonly`、plan なし、session record なし | Pass | Pass |
| 未知 ID 2 | `param_unknown`（削除扱いにしない） | Pass | Pass |
| lineage 注入：同名・別 ID | generation 2 で `param_removed`、旧 plan を更新しない | Pass（consumer 注入） | Pass（consumer 注入） |
| lineage 注入：旧 ID を再追加 | generation 3 で `param_capability_generation_mismatch`、旧 plan を更新しない | Pass（consumer 注入） | Pass（consumer 注入） |
| 正例と隔離 | raw ID 0 の A/B が各 target で `Dispatched`。誤 target と拒否値の観測は 0 | Pass | Pass |
| production post-attach mutation | 実 lifecycle による削除・再追加と PCM の負例 | NotRun：上流で未証明 | NotRun：active 中の走査制約と上流 PCM 追加証拠待ち |

`Gain`（ID 0）は `AUTOMATABLE`、plain range 0–2、既定値 1。`ReadOnlyMeter`（ID 1）は `READONLY`、plain range 0–1、既定値 1。両 ABI とも A の 0.25 と B の 0.375 を別々に観測し、拒否値 0.66 の反映に対応する PCM サンプルと、A/B の交差観測は 0 だった。lineage 注入は plan staging の検証で、動的 PCM 隔離の証拠ではない。

GUI・2Window・Realtime/Offline parity・AudioLens・独立 oracle・3OS・output Reported は NotRun（この slice の対象外）。ローカルの検証と、merge 後の対象 SHA における統合 CI の判定を分ける。

`test-pc-c4-l1` の RT テストが自動更新する `evidence/sv101/` の 2 件は、開始前に差分がなかったことを確認して生成差分だけを戻した。

検証開始後に `main` は `fa3ce2fc802e6d4b206e39c5e8c76c06649c32e8`（PPQN UI）へ進んだ。変更ファイルと lockfile には重複がない。この SHA との組み合わせはローカルで検証していない。
