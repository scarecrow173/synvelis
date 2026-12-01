# SV274 — native Luau analyzer の検証台帳

対象: Windows 11 x64（build 26300.9974）、Rust 1.99.1、mise 2026.11.2。
実装 SHA: `9bf2841dfac5bd09563d153bd6b5b24bac241ced`。CLI 補完テストの
同値な lint 修正 SHA: `bcb2914a8ab15a663a3081ba74f10ddb9fd539a6`。基点は
`6a214985`、lock は `4ad7e1e1`。着手時の `f4d1334e` とこの revision の
RF analyzer 2 crate に差分はなく、この PR に lock 差分はない。

## 受入条件と Case

| SV274 受入行 | Case | 実装の検証・保証境界 | 要求 / 結果 |
| --- | --- | --- | --- |
| AC-01 公開 Capability の診断・補完 | N-T01 | `synvelis-cli/tests/cli_analyze.rs`: 実バイナリ、live registry 注入、構文・型・未知名、補完、provenance。 | Required / Pass（OS-L1）。実 Editor は NR-01。 |
| AC-02 非公開 Capability と定義更新 | N-T03 | `synvelis-script-luau/tests/analyzer.rs::generated_snapshot_rejects_drift_and_never_completes_excluded_entries` と `synvelis-script/tests/luau.rs::project_id_alias_is_shared_by_context_and_project_target`: fixture の registry snapshot から生成して native を実走。 | Required / Pass（OS-L1）。GUI の補完更新は NR-01。 |
| AC-03 revision と GUI の分離 | N-T02 | `synvelis-script-luau/tests/analyzer.rs`: revision echo、CRLF/UTF-8 座標、補完種別。不一致を判定する既存 CLI guard を維持。 | Required / Pass（OS-L1）。非同期 Editor・実 OS は NR-01。 |
| AC-04 未提供と実行可否を分離 | N-T04 | `cli_analyze.rs` の未対応・無効入力・`script run`・native 初期化失敗と、adapter の欠落情報・契約版・能力エラー。 | Required / Pass（OS-L1）。Rhai/YAML 実装は NR-07。 |
| AC-05 同梱 native・GUI 型を漏らさない | N-T01/N-T04 | 実バイナリの native provenance と fault seam、headless 依存検査。 | Required / Pass（OS-L1）。3OS Link と配布は NR-02。 |
| AC-06 証跡の分離 | 下表 | 実 native/CLI、registry fixture、変換単体テスト、未実施の gate を区別する。形式的証明の主張はない。 | Required / 記録済み。 |

## Windows OS-L1 のコマンド

下表のテスト結果は実装に対する Example Tested。静的検査と build は
動作の合格には読み替えない。ローカル検証は変更範囲の証拠であり、
統合検証は merge 後の対象 main SHA の必須 CI で確認する。

着手時の lock `f4d1334e` では、live stub に `SynvelisProjectId` が
二度含まれ、native の定義ロードが失敗した（focused CLI: exit 101、
6 件 Fail）。生成元を修正した後、同じ lock 上で生成器 10 件と実 CLI
10 件を実行し、両コマンドとも exit 0 を確認した（実装途中の証拠）。

| Windows のコマンド | Exit | 結果 / 観測 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | Fail（環境）: `cargo fmt --all` の起動時に OS error 206（コマンド長制限）。 |
| `mise exec -- cargo fmt -p synvelis-script-luau -p synvelis-cli -p synvelis-script -- --check` | 0 | Pass（補助、対象 3 package）。全 workspace の代替ではない。 |
| `mise run check synvelis-script-luau` | 0 | Pass |
| `mise run lint synvelis-script-luau` | 0 | Pass |
| `mise run test synvelis-script-luau` | 0 | Pass: 変換 2、実 adapter 4、VM 非回帰 30。 |
| `mise run test synvelis-script --test luau` | 0 | Pass: 生成器 10、Project alias の回帰を含む。 |
| `mise run check-cli` | 0 | Pass（実装 SHA）。 |
| `mise run lint-cli` | 0 | Pass（lint 修正 SHA）。当初はテストの空文字 assertion に Clippy の指摘（exit 101）。 |
| `mise run test synvelis-cli --test cli_analyze` | 0 | Pass（lint 修正後のソース、実バイナリ 10 件）。 |
| `mise run test-cli` | 0 | Pass（lint 修正 SHA、46 件。実バイナリ `cli_analyze` 10 件を含む）。 |
| `mise run build-cli` | 0 | Pass（lint 修正 SHA）。 |
| `mise run check synvelis-automation` | 0 | Pass（lint 修正 SHA）。 |
| `mise run check synvelis-script` | 0 | Pass（lint 修正 SHA）。 |
| `mise run lint synvelis-script` | 0 | Pass（追加検証） |
| `mise run check-headless-deps` | 0 | Pass: CLI を含む 12 crate に GUI framework 依存なし。 |
| `mise exec -- prek run --all-files` | 0 | 実行した hook は Pass。対象ファイルなしの Windows 名 hook は Skip。 |

全 workspace の `fmt-check` は CI 側で再確認する。検証後の main
`3dcf3d5d` は別 issue の文書と証跡のみを変更しており、上記のコード・依存・
検証コマンドには差分がない。

## 未実施の gate

| Case | 内容 | 要求 / 結果 | 所有 gate と理由 |
| --- | --- | --- | --- |
| SV274-NR-01 | 実 GPUI Editor、遅延応答、IME・2Window・Focus・Undo・DPI・pixel | Required / NotRun | Editor の実装・Windows GUI-L2（`synvelis#114` / `synvelis#267`）。CLI で代替しない。 |
| SV274-NR-02 | macOS/Linux、3OS Native Link・同梱配布、実環境での外部プロセス非依存確認 | Deferred / NotRun | Daily Full CI の OS-L1 と各 OS の配布 gate。Windows の同梱 CLI のみが本 slice の対象。 |
| SV274-NR-04 | Editor composition、mount/dock | Deferred / NotRun | Script Editor の app/workspace 統合 slice。 |
| SV274-NR-05 | Assets token | Deferred / NotRun | Editor theme/assets の slice。 |
| SV274-NR-06 | `gpui-test` scenario・GUI lane・`check-app-*`/`test-app-*` | Deferred / NotRun | Editor GUI fixture・app gate。 |
| SV274-NR-07 | Rhai/YAML analyzer | Deferred / NotRun | 言語別 analyzer gate。既存 CLI の未対応動作とは別。 |
| 横断 | docker、`*-full`、`*-msrv`、`gw10`、`test-rt` | Deferred / NotRun | 対象外の Docker/CI、MSRV、Gateway 結合、RT 回帰 gate。 |
| 統合 | merge 後の main | Required / NotRun | Coordinator が対象 SHA の CI を確認。docs index も Coordinator が整備する。 |
