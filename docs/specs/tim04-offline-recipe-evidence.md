---
id: "SPEC-Sv128Tim04OfflineRecipeEvidence01"
type: "spec"
status: "approved"
title: "sv128 TIM-04 offline recipe plugin-state evidence"
created: "2026-12-10"
updated: "2026-12-10"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# sv128 TIM-04 offline recipe plugin-state evidence

## What Should Be Built

Issue #128 の TIM-04 slice として、plugin-state save/restore が生む per-processor outcome を、offline export recipe が消費できる構造化 evidence へ写し、offline render の Strict quality gate を processor 単位の一貫性検査へ強化する。

`synvelis-project` は `PluginStateEvidence` を追加する。永続化される `PluginStateRecord` から diagnostic を除いた recipe-facing projection であり、`processor_id`、capture-time `binding`、`project_revision`、`stored_at`、`outcome`、`external_dependencies` を持つ。`exact_eligible()` は `Captured` + `Quiescent`/`Coordinated` + exact-restorable dependency evidence のみを exact とし、`BestEffort`/`Unsupported`/`Failed`/non-exact dependency を決して exact に昇格しない。`PluginStateManifest::evidences` と `PluginStateReceipt::evidences` が全 record を同じ規則で投影し、`PluginStateQualitySummary::of_evidence` が evidence 列から既存 summary と同じ集計を導出する。

`synvelis-render` の `PluginStateRecipe` は `{ policy, evidence: PluginStateQualitySummary, records: Vec<PluginStateEvidence>, manifest_digest }` を持つ。`records` が authoritative であり、`summary()` がそこから集計を導出する。`evidence` は records 導出集計の互換ミラーで、公開 API の additive 維持（既存 consumer の field 読み取りを壊さない）のために残す。`from_save_receipt` と `from_manifest` が構築経路であり、両者とも `evidence` を `of_evidence` で充填する。`ExportReceipt.plugin_state` は request の recipe を verbatim に記録する。

## Requirements

- R1: `Standard` policy の recipe は preflight で gate せず、degraded/unsupported/failed を含む evidence も receipt に verbatim で残る。degraded evidence を exact claim に昇格しない。
- R2: `Strict` policy は project の全 processor について exactly one の evidence record を要求する。coverage は processor identity であり、record 件数の一致は coverage の証拠にならない。
- R3: `Strict` は project に存在しない processor を名指す record、同一 processor の重複 record を拒否する。
- R4: `Strict` は `exact_eligible()` でない record（`BestEffort`/`Unsupported`/`Failed`/non-exact dependency evidence）を拒否する。
- R5: `Strict` は capture-time binding を持たない record、project 側 `Unresolved` binding、binding の `descriptor`/`version`/`capability_revision` と `PluginRef` の不一致を stale evidence として拒否する。
- R6: gate は destination 生成・staging・publish の前に発火し、拒否時に destination を残さない。
- R7: evidence は `PluginStateRecord` の diagnostic detail を運ばない。`Unsupported`/`Failed` outcome は blob digest を型として持たず、捏造された state bytes を表現できない。
- R8: 本 slice は recipe evidence の構造化と gate のみを行い、render graph への plugin 実体化・blob 検証・state 適用・RCP-01 wiring は対象外とする。

## Non-goals

- plugin 実体を render graph に instantiate して state を適用する経路。
- preflight 時点での blob bytes の digest/長さ再検証（RCP-01 projection 側の責務）。
- `synvelis-app` の save/restore wiring 変更（既存 `capture_plugin_state_for_save` 経路は維持）。
- credential/secret、Ruviform Generic Plugin Adapter State 契約、無関係な GUI/RT 実装。
