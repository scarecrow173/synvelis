# TIM-04 RCP-01 recipe eligibility typed seam evidence summary

本ファイルは Issue #128 の `TIM04-RCP-01` のうち、`synvelis-project` 内で実装した plugin-state save/reload receipt と plugin 外部 asset pin の Recipe/Eligibility typed seam、および no-ungrounded-exact negative oracle の検証結果を記録する。本 slice は headless partial slice であり、Issue #128 全体や Windows virtual-first 製品受入の Pass を主張しない。

## 環境

- branch: `feat/128-tim04-rcp01-recipe-eligibility`
- 作業開始 base: `8f0d71db7e0ebded0196fd54f043670f4be1b055`（`origin/main`）
- 検証対象コード head: `1a51b18ea5f58aba6a9c11e6faef3c7472d4f9de`。後続 commit は docs/evidence のみ。最終 PR head は GitHub が記録する。
- OS/Arch: Windows / x86_64（`MINGW64_NT-10.0-26300`）
- ruviform resolved rev: `29ee79587b4c80327e7a6532722a7a519a976c52`（変更なし）
- driver: `crates/synvelis-project/tests/recipe_eligibility.rs`
- machine-readable rows: `evidence/sv128/tim04_rcp01_recipe_eligibility.jsonl`

## Seam oracle matrix

| case | verdict | observed |
| --- | --- | --- |
| `exact-capture-restored-pinned-assets` | Pass | `Coordinated`/`Quiescent` capture、同一 manifest の `Restored` reload、verified digest を持つ pinned asset だけが `RecipeExactEvidence` になる |
| `captured-BestEffort-correct-digest` | Pass | digest を保持しても `CaptureNotExact` typed unknown にとどまり、exact evidence に昇格しない |
| `unsupported` | Pass | `CaptureUnsupported` typed unsupported になり、digest を作らない |
| `failed-kinds` | Pass | `CaptureFailed`/`Timeout`/`PermissionDenied`/`Crashed`/`Corrupt`/`Unavailable`/`Missing` を typed unknown へ区別し、serialized eligibility に `digest`/`blob_digest` を出さない |
| `reload-missing-or-failed` | Pass | reload 不在、`NotCaptured`、`NeedsRebind`、typed failure、store failure、unsupported reload は exact evidence にしない |
| `external-asset-non-pinned` | Pass | `Unknown`/`Unpinned`/`Unresolvable`/`Live` asset は exact evidence にしない。pinned positive case との対比を確認 |
| `inconsistent-input` | Pass | quality summary mismatch、coverage mismatch、manifest identity 欠損、save/reload manifest mismatch、duplicate record/reference を input error として fail-closed に返す |

## Canonical verification lane

ローカル検証は変更範囲の検証であり、merge 後の main SHA に対する統合検証とは区別する。`InfrastructureFailure` を Pass に読み替えない。

| command | exit code | verdict / observed |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure。Windows で `cargo fmt --all` が workspace 全 Rust file を 1 つの rustfmt command line へ連結し、`os error 206` になる既知の環境制限。補助証拠 `cargo fmt -p synvelis-project -- --check`（canonical ではない）は exit 0。 |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run lint synvelis-project` | 0 | Pass（clippy warnings denied） |
| `mise run test synvelis-project --test plugin_state` | 0 | Pass。27 passed / 0 failed |
| `mise run test synvelis-project --test store_publish` | 0 | Pass。18 passed / 0 failed |
| `mise run test synvelis-project --test head_cas` | 0 | Pass。9 passed / 0 failed |
| `mise run test synvelis-project` | 0 | Pass。746 passed / 0 failed / 3 ignored。`recipe_eligibility` は 6 passed / 0 failed |
| `mise run test-project-real-fs` | 0 | Pass。3 passed / 0 failed。process kill/publish atomicity 非退行 |
| `mise run test-rt` | 0 | Pass。filter `rt_` で 192 passed / 0 failed / 14 ignored（3819 filtered out） |
| `mise run check-headless-deps` | 0 | Pass。`no GUI framework deps in 12 headless crates` |
| `cargo test -p synvelis-render --test tim04_rcp01_state_projection` | 0 | 補助証拠（canonical = mise）。lease 外 persisted projection の非退行。10 passed / 0 failed |

## Fail-closed compatibility

- `PluginStateManifest` schema、`PLUGIN_STATE_SCHEMA_VERSION`、Project schema、canonical render recipe shape、recipe key layout、`CANONICALIZATION_VERSION` は変更していない。
- HEAD/readback/Indeterminate Publish reconcile、publish atomicity、restore admission の意味論は変更していない。既存 `plugin_state`/`store_publish`/`head_cas` と full package test で非退行を確認した。
- `synvelis-render` persisted projection は変更していない。projection test は補助証拠として記録する。
- RT callback/state-save path に filesystem IO は追加していない。seam は pure data transformation である。

## pstack Verification

- Runtime Verification: Pass（required headless executable scope）。pstack GUI runtime drive は NotApplicable（本 slice は GUI/Native Dock ではなく headless `synvelis-project` typed seam）。実行済み runtime evidence は `recipe_eligibility` focused test、`synvelis-project` package 全 test、real-FS lane、workspace rt-filtered lane の exit 0 である。`check`/`lint`/`check-headless-deps` は static/boundary verification であり runtime proof へ昇格しない。`mise run fmt-check` は Windows `os error 206` の InfrastructureFailure であり Pass に計上しない。
- Formal Verification: NotRun。本 slice は Kani/TLA+/model checking/proof artifact、journal wire codec、authorization boundary、concurrency/model proof target を追加・変更していない。canonical tests は executable oracle であり formal proof とは主張しない。
- pstack session subagent review: NotRun。Dispatch は helper worker/sub-dispatch を認めず、単一 worker で実装・検証したため。independent reviewer lane は実行していない。

## Branch CI observation

PR #855 作成直後の head `58dfd5a0302a4e75461c7ccaa1bb452a79cfe192` に対して `gh pr checks 855 --repo scarecrow173/synvelis` を実行したが、`no checks reported` であった。これは empty checks を Pass と読み替えない NotRun である。`.github/workflows/ci.yml` は workflow_dispatch 専用で、Daily CI が main 検証を担うため、branch push による必須 CI はこの slice の完了ゲートにしない。

## Non-claims / 残件

- Issue #128 全体、Windows Virtual-first 製品受入、実 VST3/CLAP/AU、市販 plugin、物理機材、AudioLens cross-gate、3OS final acceptance は `NotRun`。
- 実 plugin ABI EXT-L3、offline render/export 実行、production composition wiring、GUI/Native Editor は本 slice 外。
- crash/timeout/permission/blob corruption matrix の拡張、Undo/History/Copy Restore での品質維持の残検証は後続。
- `synvelis-render`/`synvelis-player`/`synvelis-app` への seam 接続は lease 外の残件。
- docs index（`docs/**/README.md`）はこの slice では更新せず、Coordinator が統合時に整備する。
