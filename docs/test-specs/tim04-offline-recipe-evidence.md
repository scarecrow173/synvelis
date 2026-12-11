---
id: "TSPEC-Sv128Tim04OfflineRecipeEvidence01"
type: "test-spec"
status: "approved"
title: "sv128 TIM-04 offline recipe plugin-state evidence test spec"
created: "2026-12-10"
updated: "2026-12-11"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/tim04-offline-recipe-evidence.md"
    - "docs/designs/tim04-offline-recipe-evidence.md"
---

# sv128 TIM-04 offline recipe plugin-state evidence test spec

## Purpose

`synvelis-project` の `PluginStateEvidence` 投影と `synvelis-render` の offline recipe Strict gate が、Issue #128 の per-processor 一貫性を fail-closed に検証する。実 plugin ABI・GUI-L2・EXT-L3 lane は対象外であり、mock port/store と `StaticProcessorHost` の headless 検証に限定する。

## Rules

- R1: `PluginStateEvidence::of_record` は `PluginStateRecord` の全フィールド（`processor_id`/`binding`/`project_revision`/`stored_at`/`outcome`/`external_dependencies`）を保持し、`detail` diagnostic を運ばない。`PluginStateManifest::evidences` と `PluginStateReceipt::evidences` は同一 record 順で同一 evidence を返す。
- R2: `exact_eligible()` は `Captured` + `Quiescent`/`Coordinated` + `SelfContained`/pinned `Referenced` dependency のみ true。`BestEffort`、`Unsupported`、`Failed`、`Unknown`/非 exact dependency は false。`quality()`/`blob_digest()` は blob-less outcome で `None` を返す。
- R3: `PluginStateQualitySummary::of_evidence` は同一 record 集合に対し `of`/receipt `summary` と一致する集計を返し、records と summary が乖離しない。
- R4: `Strict` + project 全 processor の exact evidence（binding 一致・exact dependency・revision 一致）を `from_store_head`/`from_store_manifest` で store admission した recipe は `preflight_static_with_plugin_state_evidence` を通過し、`export_with_host_and_plugin_state_evidence` が `Completed` で `EvidenceExportReceipt` に records と admission proof を残す。
- R5: `Strict` は `BestEffort`/`Unsupported`/`Failed` のいずれかを含む evidence、exact dependency でない evidence、project `Unresolved` binding、`descriptor`/`version`/`capability_revision` 不一致を `PreflightError::PluginStateQuality` で拒否する。capture-time binding 不在の `Captured` record は admission が `MissingCaptureBinding` で拒否する。
- R6: `Strict` は coverage を processor identity で検査し、欠落・重複・project 外 processor を名指す record・同数異 ID を拒否する。processor を持つ project への空 records は vacuous に通過せず、processor を持たない project の空 records は一律 reject しない。
- R7: gate 拒否は `ExportStage::Preflight` の `Failed` であり、destination file を生成しない。
- R8: `Standard` は degraded/unsupported/failed・binding なし・project 外 processor を含む evidence を gate せず、`Completed` receipt の `plugin_state` に verbatim で記録し、`summary().exact_eligible()` が false のままである。同 receipt の `export.plugin_state`（legacy view）は `None` のままである。admission の無い caller-asserted evidence も `admission: None` のまま verbatim に記録される。
- R9: `PluginStateEvidenceRecipe::from_save_receipt` は receipt の `evidences()` と `manifest_digest` を保持し `admission: None` を返し、`summary()` が exact evidence 集合で `exact_eligible()` を返す。`PluginStateEvidenceRecipe` は集計 mirror field を持たず `summary()` が records から都度導出する。
- R10: `Strict` は store admission の欠落・recipe との不一致（records/digest の事後変更を含む）・`manifest_digest` 欠落・`project_revision` 不一致を拒否する — 未検証 evidence（struct literal、`from_save_receipt`、`from_manifest`）は verified exactness を生成できない。
- R11: evidence recipe と legacy `ExportRequest.plugin_state` の同時指定は preflight で拒否し、evidence entry point の `Completed` receipt は `export` view に legacy recipe を持たない。`None` の evidence recipe は plugin-state claim を行わず legacy `export` と同じく完了する。
- R12: Evidence Admission Boundary — `from_store_head`/`from_store_manifest` は manifest を `PluginStateStore` から読み、content-derived name・digest・parse・schema・duplicate・`Captured` record の binding 存在・全 captured blob の実在性と digest/長を fail-closed で検証する。missing/corrupt blob・misnamed manifest・malformed/unsupported schema・duplicate processor は `PluginStateProjectionError` で拒否される。blob 検証は `PersistedPluginStateProjection` と同一の `validate_blob` 規則を共有する。
- R13: legacy contract は additive に維持される — `tests/tim04_plugin_state.rs` は main と同一内容のまま compile・pass し、`PluginStateRecipe { policy, evidence, manifest_digest }` literal 構築、`ExportRequest.plugin_state` 代入、`ExportReceipt.plugin_state` 読み取り、`ExportOutcome` pattern matching が壊れない。

## Verification lanes

- headless: `mise run test synvelis-project`（`tests/plugin_state.rs` の evidence projection test）、`mise run test synvelis-render`（`tests/tim04_plugin_state.rs` の legacy contract 回帰と `tests/tim04_plugin_state_evidence.rs` の evidence gate 行列・e2e・ambiguity）。
- NotRun: 実 plugin ABI state save/restore、GUI-L2 export 操作、EXT-L3 lane — 本 slice は recipe evidence 構造と preflight gate のみを変更し、これらの lane の contract を変更しない。確認手順は既存 `tim-04-real-abi-state` / `tim-04-l1-state-fault` test-spec の lane 定義に従う。
