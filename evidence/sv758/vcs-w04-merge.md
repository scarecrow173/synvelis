# VCS-W04 3-way Semantic Merge — ローカル検証

2026-12-02、Windows x64 / Rust 1.99.1。着手時に fetch した `origin/main` は `6d8e993a9d626ca8f6c019913040bd71d740fa78`。最終の実装差分に対する実測を記す。

| コマンド | 結果 |
| --- | --- |
| `mise run test synvelis-project` | Pass: 695 passed、0 failed、3 ignored。既存の実 FS 専用 probe 3 件は実行対象外。 |
| `mise run lint synvelis-project` | Pass: all targets、warnings denied。 |
| `mise run check synvelis-project` | Pass: all targets。 |
| `mise exec -- cargo fmt -p synvelis-project -- --check` | Pass: Windows の既知の workspace fmt コマンド長制限を避け、対象パッケージに限定。 |

`vcs_w04_merge_contract` は 11 tests passed、0 failed、0 ignored。対象と oracle は [テスト仕様](../../docs/test-specs/vcs-w04-merge.md) を参照。

| Case | 結果 |
| --- | --- |
| VCSW-MERGE-01 | Pass: 別対象と同一対象・別属性、スコープ制限。 |
| VCSW-MERGE-02 | Pass: 同一属性の編集を競合として保持。 |
| VCSW-MERGE-03 | Pass: 両方向の削除対編集、共通削除。 |
| VCSW-MERGE-04 | Pass: 同種と異種の作成 ID 衝突、別 Project。 |
| VCSW-MERGE-05 | Pass: 同じ snapshot digest の未検証 opaque state。 |
| VCSW-MERGE-06 | Pass: asset 欠落、取得可否不明、digest-only の同時編集を区別。 |
| VCSW-MERGE-07 | Pass: schema・projection 不整合、投影外の変更。 |
| VCSW-MERGE-08 | Pass: 決定性、読み取り専用 oracle、redacted `Debug`、予算超過。 |

対象 main SHA の OS-L1 最終受入は NotRun（Windows はローカルの対象クレート検証のみ。macOS/Linux は未実行）。実 Git repository の経路と W05 との接続はこの headless 検証の対象外。
