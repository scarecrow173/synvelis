---
id: "TSPEC-Sv128Tim04OfflineRecipeEvidence01"
type: "test-spec"
status: "approved"
title: "sv128 TIM-04 offline recipe plugin-state evidence test spec"
created: "2026-12-10"
updated: "2026-12-10"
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
- R4: `Strict` + project 全 processor の exact evidence（binding 一致・exact dependency）は `preflight_static` を通過し、`export_with_host` が `Completed` で receipt に records を残す。
- R5: `Strict` は `BestEffort`/`Unsupported`/`Failed` のいずれかを含む evidence、exact dependency でない evidence、capture-time binding 不在、project `Unresolved` binding、`descriptor`/`version`/`capability_revision` 不一致を `PreflightError::PluginStateQuality` で拒否する。
- R6: `Strict` は coverage を processor identity で検査し、欠落・重複・project 外 processor を名指す record・同数異 ID を拒否する。0 processor project の空 records は vacuous に通過する。
- R7: gate 拒否は `ExportStage::Preflight` の `Failed` であり、destination file を生成しない。
- R8: `Standard` は degraded/unsupported/failed・binding なし・project 外 processor を含む evidence を gate せず、`Completed` receipt に verbatim で記録し、`summary().exact_eligible()` が false のままである。
- R9: `PluginStateEvidenceRecipe::from_save_receipt` は receipt の `evidences()` と `manifest_digest` を保持し、`summary()` が exact evidence 集合で `exact_eligible()` を返す。`PluginStateEvidenceRecipe` は集計 mirror field を持たず `summary()` が records から都度導出する。records 導入前の `PluginStateRecipe { policy, evidence, manifest_digest }` literal 構築と field 読み取りが引き続き compile できる（additive API）。

## Verification lanes

- headless: `mise run test synvelis-project`（`tests/plugin_state.rs` の evidence projection test）、`mise run test synvelis-render`（`tests/tim04_plugin_state.rs` の gate 行列と e2e）。
- NotRun: 実 plugin ABI state save/restore、GUI-L2 export 操作、EXT-L3 lane — 本 slice は recipe evidence 構造と preflight gate のみを変更し、これらの lane の contract を変更しない。確認手順は既存 `tim-04-real-abi-state` / `tim-04-l1-state-fault` test-spec の lane 定義に従う。
