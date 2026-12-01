# TIM-03 Capability Matrix — 検証

`Refs #127`。以下は変更範囲のローカル検証であり、統合・製品受入ではない。統合後の main SHA に対する必須 CI の確認は Coordinator が行う。

- 実行環境: Windows x86_64 `10.0.26300.9974`、`rustc 1.99.1 (58cf8f9c3 2026-10-13)`、`x86_64-pc-windows-msvc`、通常の dev/test profile。
- 実装・検証対象 SHA: `9cb9f67b1ef095b7fc8a707a313bfa8e6a0d46d1`。
- 基点: `87c30d8fab4dbcb927c26e299bf0abdd5762b226`。`git merge-base --is-ancestor` で `2deef23a` と `6b077170` を確認した。
- Ruviform: `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`（`Cargo.lock`）。manifest/lock に差分なし。

## 正規検証

| コマンド | Exit | 結果 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | Fail（環境）: Windows `os error 206` で workspace rustfmt を起動できない |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run lint synvelis-player` | 0 | Pass |
| `mise run test synvelis-player` | 0 | Pass: 新規 matrix policy 3 件を含む。ignored は実行済みに数えない |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass |
| `mise run test synvelis-app` | 0 | Pass: 通常回帰。artifact-dependent の ignored は未実行 |
| `mise run test-tim03-capability-matrix` | 0 | Pass: 実 ABI の CLAP/VST3 の 2 件、0 failed / ignored / filtered |
| `mise run test-tim03-frame-boundary-matrix` | 0 | Pass: Player 46 件、実 ABI 2 件 |
| `mise run test-tim03-automation-frame-matrix` | 0 | Pass: 2 件 |
| `mise run test-tim03-stateful-boundary` | 0 | Pass: 2 件、両 ABI の完走マーカーを確認 |
| `mise run test-tim03-fault-isolation` | 0 | Pass: 6 件。全 fault mode の認証ではない |
| `mise run test-tim03-production-transport` | 0 | Pass: 4 件 |
| `mise run test-tim03-loop-automation-coexistence` | 0 | Pass: 2 件。同一プラグイン内の順序は認証外 |
| `mise run test-rt` | 0 | Pass: 179 passed、0 failed、10 ignored（未実行） |
| `mise run check-headless-deps` | 0 | Pass: headless 12 クレートに GUI framework 依存なし |
| `mise run check-ruviform-rev` | 1 | Fail（環境）: worktree の UI vendor REV `20a24a66ee90f4d462224391e78c10c93f4f31ba` が lock と不一致。lease 外につき未変更 |
| `mise exec -- prek run --all-files` | 0 | 実行対象の hook は Pass（対象ファイルなしの Windows 名 hook は Skipped） |

ユーザー指定の format 代替証拠 `mise exec -- cargo fmt -p synvelis-player -p synvelis-app -- --check` は exit 0。canonical `fmt-check` の Pass ではない。

## 判定範囲

[matrix.jsonl](matrix.jsonl) は canonical lane のテスト出力を、テスト対象 SHA と exit 0 を照合して保存した。`test_gain` の実 PCM とイベント時刻だけが認証対象。合格点、未測定点、非対応理由は [実測記録](tim03-capability-matrix.md) を参照。

保証種別は実行例の検証（Example Tested）。Formal Verification、RF `#628` 固定 oracle、Windows GUI-L2/EXT-L3、macOS/Linux OS-L1、AudioLens との比較、offline export は NotRun。docs index は変更・再生成していない。
