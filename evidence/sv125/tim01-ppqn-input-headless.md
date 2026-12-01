# TIM-01 任意 PPQN 入力の headless 証跡

- 対象: Synvelis base `6a214985cc4d948db7cc9598630b6b4926256a34`、実装 commit `65d97ba790336c640b33e570f9efe43533f9b16a`、Ruviform `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`。Rust 3 ファイルの `git diff --binary` を `git hash-object --stdin` で照合した値は `f1ca27aa7443b74b25188ceb5584f3083ac98673`。
- 環境: Windows x86_64 `10.0.26300.9974`、Rust `1.99.1` MSVC、mise `2026.11.2`。MSRV レーンは Rust `1.89.0` 指定。
- OS-L1 fixture: `ViewHost::submit_input` → `rvf.ui.command.v1` Action → 本番 `NativeShell` / `syn.project.ppqn` → FakeDriver のコマンドレシート → spec 再投影。
- 検証条件: [任意 PPQN 入力のテスト仕様](../../docs/test-specs/tim-01-ppqn-input.md)を参照。

## 正規レーン

| コマンド | Exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | NotRun。Windows のプロセス起動で `os error 206`。整形比較には到達しなかった |
| `mise run test synvelis-app --test tim01_ppqn_widget` | 0 | Pass。15 件、失敗・ignored なし |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass |
| `mise run test synvelis-app` | 0 | Pass。513 passed / 0 failed。30 ignored は NotRun |
| `mise run test-rt` | 0 | Pass。`rt_` フィルターで 179 passed / 0 failed。10 ignored は NotRun |
| `mise run check-app-native` | 0 | Pass。`native` の全ターゲットを型チェック |
| `mise run lint-app-native` | 0 | Pass。`native` の全ターゲットに Clippy `-D warnings` |
| `mise run test-app-gpui` | 0 | Pass。534 passed / 0 failed（`scenario_gpui` 5 件を含む）。30 ignored は NotRun |
| `mise run test-msrv` | 0 | Pass。Rust `1.89.0` で 3,710 passed / 0 failed。48 ignored は NotRun |

native の両レーンで依存 `proc-macro-error2 v2.0.1` の将来互換性に関する Cargo 警告が出た。抑制はしていない。

補助証拠（canonical = mise）: `mise exec -- rustfmt --check --edition 2024 crates/synvelis-app/src/screens.rs crates/synvelis-app/src/ui_ops.rs crates/synvelis-app/tests/tim01_ppqn_widget.rs` は exit 0。変更した Rust ファイルだけを対象とし、Workspace の `fmt-check` を代替しない。

文書監査 `audit_docs.js --type all --json` は exit 0。ただし追加文書に index 未同期、および Document Registry 3 が段階移行対象とする plan・task・test-spec・impl の旧配置を報告する。指定パスを維持し、index は Coordinator が統合時に整備する。

## 受入行 4 の OS-L1 判定

Required / Pass。入力 spec に上下限を確認した。`exact` では任意値 `2400` と境界値 `1` / `32767` が確定されるまで現行値は不変だった。奇数 tick の fixture では `2400` の `exact` プレビューが不適用となり、`round/nearest_even` では適用可能と表示された。取消後の値は `960` のままだった。

範囲外・非整数文字列は Action を発行せず、偽造 Action は op で拒否された。推奨値ボタンの既存ケースも同じ実行で確認した。

## 対象外と後続

- 受入行 1–3 は NotRun（本スライスでは再受入しない）。広域非回帰レーンの結果を Save/Reload や RT 丸め等の個別受入証拠に読み替えない。
- 行 4 の実 Window・画素・フォーカス・IME・実 OS 操作は Deferred / NotRun。現行 pin の GPUI renderer は `ComponentSpec::Input` を描画せず、`render.rs` の unsupported component 経路に進む。`ruviform#1112` の renderer 対応後に別途 GUI-L2 で検証する。
- 形式的検証は NotRun。整数パースや既存時刻演算の実装変更はなく、接続契約の検証に mounted fixture を用いる。
- 統合検証は NotRun。ローカル検証は変更範囲の証拠であり、統合受入には merge 後の対象 SHA の CI 証拠が必要。
