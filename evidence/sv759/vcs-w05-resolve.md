# VCS-W05 競合解決と制御付き適用 — ローカル検証

2026-12-02、Windows 11 Pro x64 (10.0.26300.0)、Rust 1.99.1 MSVC、Git 2.54.0.windows.1。対象実装は `scarecrow173/synvelis@ca90954f045ff66bfa4a48fb4a599bb7094920ba`。着手時に fetch した `origin/main` は `9623a646fcf1f6de609fa75e7208c6b669712d65`。Ruviform 解決 rev は `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7`。Cargo の既定 Feature で実行した。

| コマンド | 結果 |
| --- | --- |
| `mise run test synvelis-project` | Pass: 708 passed、0 failed、3 ignored。既存の実 FS 専用 probe 3 件は今回の実行対象外。 |
| `mise run lint synvelis-project` | Pass: all targets、warnings denied。 |
| `mise run check synvelis-project` | Pass: all targets。 |
| `mise exec -- cargo fmt -p synvelis-project -- --check` | Pass: Windows の既知の workspace fmt コマンド長制限 (OS error 206) を避け、対象パッケージに限定。 |

`vcs_w05_resolve_contract` は 13 passed、0 failed、0 ignored。実装の Example Tested 証拠であり、fixture と独立 oracle は [テスト仕様](../../docs/test-specs/vcs-w05-resolve.md) を参照。

| Case | 判定と観測 |
| --- | --- |
| VCSW-RESOLVE-01 | Pass: Base / Ours / Theirs / Manual、同一エンティティの独立属性、Undo 一件、伏字。 |
| VCSW-RESOLVE-02 | Pass: stale Revision と Revision 上限では Live、Undo、ID 発行位置が不変。 |
| VCSW-RESOLVE-03 | Pass: fingerprint 不一致・同一 Revision の Live 差・端点順序・同 digest の別 provenance を拒否。 |
| VCSW-RESOLVE-04 | Pass: 未選択・未承認・未知の番号・cancel・曖昧な同一性を拒否。削除する候補を含む操作は全体が `Unsupported(Removal)` で、削除を選ばない fixture は適用可能。削除機能そのものは Unsupported。 |
| VCSW-RESOLVE-05 | Pass: ACK gap 後の再送、確定済みの再送、no-op の再送で二重適用なし。Undo 履歴なしでは `JournalIndeterminate`。 |
| VCSW-RESOLVE-06 | Pass: スキーマ違反の Manual と取得不能 blob で部分書き込み・ID 消費なし。 |
| 保存 / Reload / 2View / untouched | Pass: 同じ Writer を読む二つの query が一致。適用前の Saved HEAD、対象外 asset、実 Git の HEAD・index・worktree が不変。明示保存後に結果を reload できる。 |

| 受入範囲 | 状態 |
| --- | --- |
| Windows OS-L1 | 対象パッケージのローカル検証は Pass。対象 main SHA の統合受入は NotRun。 |
| macOS / Linux OS-L1 | Required / NotRun（この Windows 実行の対象外）。 |
| GUI-L2 | NotRun（headless slice の対象外。実 2Window としては未検証）。 |
| EXT-L3 | NotApplicable（実 plugin・デバイス・外部 provider 接続の変更なし）。 |
