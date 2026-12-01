# TIM-04 RCP-01 persisted state projection evidence summary

本ファイルは Issue #128 の `TIM04-RCP-01` のうち、保存済み manifest の recipe projection と artifact lookup の実行結果を記録する。実 ABI offline の結果は Windows x86_64 の L1 `test_stateful` baseline に限定する。

## 環境

- OS/Arch: Windows / x86_64
- ruviform resolved rev: `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491`
- plugin-state manifest schema: `PLUGIN_STATE_SCHEMA_VERSION = 1`
- store backend: `InMemoryPluginStateStore`（`synvelis-project` の保存契約を使う deterministic fixture）
- projection input: store HEAD / explicit manifest / manifest bytes
- driver: `crates/synvelis-render/tests/tim04_rcp01_state_projection.rs`
- machine-readable rows: `evidence/sv128/tim04_rcp01_state_projection.jsonl`

## 証拠生成コマンド

同じ証跡ディレクトリに `mise run test-tim04-l1` の出力を生成し、`SYNVELIS_TIM04_RCP01_EVIDENCE_DIR` を設定して `mise run test synvelis-render` を実行した。コマンドの詳細は [offline attestation 証跡](tim04-offline-attestation.md)、exit code は [verification.md](verification.md) を参照。

## Projection matrix verdict

| case | verdict | observed |
| --- | --- | --- |
| `captured-Coordinated` | Pass | blob bytes digest を検証した evidence が `RecipeResolution::Resolved` に入る |
| `captured-Quiescent` | Pass | blob bytes digest を検証した evidence が `RecipeResolution::Resolved` に入る |
| `captured-BestEffort` | Pass | exact-ineligible な typed `Unknown` になり、BitExact/Exact eligibility に昇格しない |
| `unsupported` | Pass | digest を捏造せず typed `Unknown` になる |
| `failed-timeout` | Pass | blob-less failure kind を保持して typed `Unknown` になる |
| `missing-evidence` | Pass | valid manifest に record がない場合だけ `PluginStateUnknown` になる |
| `missing-blob` | Pass | persisted `Captured` record が参照する blob がない場合は projection error になり、exact evidence にならない |
| `artifact-lookup-non-resolved` | Pass | verified artifact candidate が存在しても non-`Resolved` resolution では `LookupOutcome::Unknown`、control では `EligibleExact` |
| `real-plugin-offline-render`（VST3 / CLAP） | Pass | 実測 WAV の PCM digest と coordinated state digest を照合。専用 profile の `EligibleExact` と、同じ state の `BestEffort` に対する `Unknown` を確認 |

test 側では `Failed` kind として `CaptureFailed`、`Timeout`、`PermissionDenied`、`Crashed`、`Corrupt`、`Unavailable`、`Missing` の全件を `UnknownCause::PluginStateDegraded.failure_kind` に保持した typed `Unknown` へ写像することを確認した。integrity test では HEAD absence、invalid manifest name、HEAD/manifest/blob read failure、malformed JSON、schema version mismatch、duplicate processor、manifest digest mismatch、missing/corrupt blob を projection construction error として確認した。

## Fail-closed oracle

- `Coordinated` / `Quiescent` だけが exact-eligible evidence になる。
- `BestEffort` は digest が正しくても exact-eligible にしない。
- `Unsupported` / `Failed` は blob を持たないため、empty/zero/fake digest を作らない。
- missing/corrupt/unreadable blob、manifest digest mismatch、schema mismatch、duplicate processor は projection error であり、空 evidence の成功と混同しない。
- non-`Resolved` resolution を artifact lookup に渡した場合、candidate を列挙せず `LookupOutcome::Unknown` にする。

## Canonical compatibility

`PluginStateEvidence { digest, quality }` の serialized shape、`RECIPE_SCHEMA_VERSION = 1`、`CANONICALIZATION_VERSION = 1` を変更していない。`Unsupported` / `Failed` の詳細は resolution-time の typed unknown にとどめ、canonical recipe bytes に入れていない。

## Canonical verification lane

ローカル検証は変更範囲の検証であり、merge 後の main SHA に対する統合検証とは区別する。

offline adoption の検証結果は [verification.md](verification.md) を参照。

## Non-claims / 残件

- full Synvelis export、L0、sub-max split、ABI 全体、製品 registry/discovery、GUI、3OS 最終受入を Pass と主張しない。
- GUI/Native Editor、AU、市販 plugin、物理機材、AudioLens cross-gate、3OS 最終受入は実施していない。
- docs index（`docs/**/README.md`）はこの slice では更新せず、Coordinator が統合時に整備する。
