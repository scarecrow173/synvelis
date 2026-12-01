# TIM-04: 合意付き状態取得の採用

この変更は `PluginStateHost::capture` が Ruviform の取得結果から保存品質を判定する範囲に限る。対象の Ruviform は `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`、Synvelis の検証基準コミットは `66da6e3d61f9239e725fd046cb677dfc5b2c49d0`。検証環境は Windows 11 Pro 10.0.26300 x86_64、Rust 1.99.1。

## 要求モードと達成品質

| 要求モード・条件 | 取得方法 |
| --- | --- |
| `Coordinated` | `BeginStateCapture` で合意を試み、返されたトークンを `CaptureState(Agreed)` に一度だけ渡す |
| `Coordinated` で合意非対応、または処理中に開始を拒否された | `CaptureState(AdHoc)` で取得する |
| `Quiescent` / `BestEffort` | 合意を試みず `CaptureState(AdHoc)` で取得する |

品質は要求モードから決めない。ホストが `VerifiedAgreement` を返せば `Coordinated`、`HostStableBoundary` を返せば `Quiescent` とする。ただし取得時の lifecycle が前後の観測と矛盾する場合、処理中を観測した場合、および `Unverified` の場合は `BestEffort` とする。したがって、`BestEffort` 要求でも停止中の安定した取得は `Quiescent` となる。合意開始後にトークンの検証やプラグインの合意処理が失敗した場合は、別の取得で成功に置き換えず、ホストのエラーを既存の型付き失敗に変換する。

## ABI マトリクス

Windows 上で Ruviform の正規 VST3 / CLAP ABI fixture を使った。L0 は同一プロセスの production `PluginHost`、L1 は既存の専用テスト runner を経由する別プロセスである。L1 の `WIRE_CAPABILITY_STATE_CAPTURE` は runner が取得コマンドを処理できることを示す。個々のプラグインの合意対応を示すものではない。

`test_stateful` の合意インターフェースは fixture 専用であり、市販プラグインや一般の VST3 / CLAP の対応を示すものではない。`test_fault` と VST3 の `test_stateful_single` は状態バイトを返すが合意には対応しない。`test_gain` は状態取得自体が `Unsupported` であり、blob や達成品質は記録しない。失敗結果に取得診断が含まれないため、`test_gain` の合意非対応は別の `BeginStateCapture` 呼び出しで確認する。

[ケース記録](coordinated-capture-adoption.jsonl)には L0・L1 それぞれ 42 件を収録した。各経路とも状態取得の `Pass` が 30 件、`test_gain` の `Unsupported` が 12 件、`Fail` と `NotRun` は 0 件だった。両形式の `test_stateful` は停止中の `Coordinated` 要求で `VerifiedAgreement` を返し、処理中は ad-hoc の `Unverified` を返した。合意非対応で状態取得に対応する fixture は停止中に `HostStableBoundary`、処理中に `Unverified` を返した。

同じ JSONL に Strict と保存・復元の検証結果を各 5 件収録した。L0・L1 の `test_stateful` は停止中の `Coordinated` で Strict save に成功し、処理中の `BestEffort` は `QualityRejected` になった。L0 の `test_stateful_single` は停止中の `Quiescent` で Strict save に成功し、処理中は同じく拒否された。既存の blob 構造・ダイジェストと独立 PCM の比較も成功した。

再実行時は `SYNVELIS_TIM04_REAL_ABI_EVIDENCE_DIR` と `SYNVELIS_TIM04_L1_EVIDENCE_DIR` にそれぞれ空の出力先を指定する。L1 は JSONL に追記するため、既存の出力先を使うと別実行の証拠が混ざる。

## ローカル検証

| コマンド | 終了コード | 判定 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | Fail: Windows が workspace 全体の rustfmt 呼び出しを `os error 206` で拒否 |
| `mise exec -- cargo fmt -p synvelis-player -- --check` | 0 | Pass: パッケージに絞った補助検証 |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass |
| `mise run test synvelis-player` | 0 | Pass: 391 件成功。ABI 専用の 12 件はこのコマンドでは未実施 |
| `mise run test-tim04-real-abi` | 0 | Pass: 専用テスト 8 件。上記 L0 マトリクスを含む |
| `mise run test-tim04-l1` | 0 | Pass: 専用テスト 4 件。上記 L1 マトリクスを含む |
| `mise run test-rt` | 0 | Pass: 179 件成功、失敗 0 件、ignore 10 件 |
| `mise run check-headless-deps` | 0 | Pass: 対象 12 クレートに GUI フレームワーク依存なし |
| `mise run check-ruviform-rev` | 1 | Fail: 既存 UI vendor の `REV` が `20a24a66ee90f4d462224391e78c10c93f4f31ba`。lockfile は `4ad7e1e1…` のまま |

UI vendor の同期はこの変更の範囲外であるため行っていない。`Cargo.lock` は基準コミットと同一である。これらはローカルの結果であり、マージ後の main SHA に対する統合検証は未実施。main の検証は Daily CI で判定する。

最終ブランチの基点は `fa3ce2fc802e6d4b206e39c5e8c76c06649c32e8`。基点の更新は `synvelis-app` の PPQN 入力と関連文書のみで、`synvelis-player`、プロジェクト型、依存解決、検証タスクには差分がない。workspace を対象とする `test-rt` は更新後にも再実行した。他の検証と JSONL は上記の検証基準コミットで取得した。

検証には実 ABI の実行と独立 PCM・blob の照合を用いた。pstack の cloud owner・独立レビューはこの作業の委譲禁止に従って実施していない。

## 保証範囲

Strict save は取得品質を判定する。`exact_eligible` は `Coordinated` または `Quiescent` が全対象プロセッサーをカバーしたことを表し、オフライン出力の BitExact、RT Active、製品受入を意味しない。production composition wiring、offline render attestation、GUI、実機・市販プラグイン・最終製品受入、macOS/Linux、AudioLens の統合検証は未実施。形式的証明は実施していない。docs index は統合時に Coordinator が整備する。
