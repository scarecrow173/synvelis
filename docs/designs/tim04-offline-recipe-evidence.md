---
id: "DESIGN-Sv128Tim04OfflineRecipeEvidence01"
type: "design"
status: "approved"
title: "sv128 TIM-04 offline recipe plugin-state evidence design"
created: "2026-12-10"
updated: "2026-12-10"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  implements:
    - "docs/specs/tim04-offline-recipe-evidence.md"
---

# sv128 TIM-04 offline recipe plugin-state evidence design

## 責務境界

`synvelis-project` は plugin state の capture、save、manifest、receipt、restore 契約を所有する。`PluginStateEvidence` はその保存済み per-processor outcome を recipe 面へ投影する型であり、capture identity・binding provenance・quality class・blob digest・external dependency evidence を持つが、store/port の diagnostic detail は持たない。diagnostic は persisted `PluginStateRecord` 側に残る。

`synvelis-render` は offline export recipe とその preflight gate を所有する。`PluginStateRecipe` は policy・per-processor evidence records・manifest digest を持ち、集約 `PluginStateQualitySummary` は `records` から `PluginStateQualitySummary::of_evidence` で導出する。`records` が authoritative であり、`summary()` は常に records から再集計する。公開 field `evidence` は records 導出集計の互換ミラーとして残す — records 導入前の API shape `{ policy, evidence, manifest_digest }` を読む既存 consumer を壊さないためであり、両 constructor が `of_evidence` で充填する。手組みの recipe では `evidence` と `records` が乖離しうるが、gate と `summary()` は records のみを読むため fail-closed 性は損なわれない。

## Data shape

`PluginStateEvidence` は `PluginStateRecord` の recipe-facing projection である。`PluginStateEvidence::of_record` / `From<&PluginStateRecord>` が唯一の投影経路で、`PluginStateManifest::evidences` と `PluginStateReceipt::evidences` が manifest/receipt 全件を同じ規則で写す。`Unsupported`/`Failed` outcome は blob digest を型として持たないため、evidence が capture されなかった blob を捏造できない。

`PluginStateRecipe` の構築経路は二つである。`from_save_receipt` は save receipt の `evidences()` と `manifest_digest` をそのまま運び、policy だけを呼び出し側が指定する。`from_manifest` は parse 済み manifest と content digest から同じ投影を行う。どちらも records を複製せず投影し、policy は recipe 消費側（offline export の要求 quality）の属性として保持する。両 constructor は `evidence` を `PluginStateQualitySummary::of_evidence(&records)` で充填し、互換 field と records が構築時点で一致する。

## Preflight gate

`preflight_plugin_state` は `preflight_static` の一部として、destination へ一切触れる前に評価される。`Standard` policy は gate せず、receipt が evidence を verbatim に記録する。`Strict` policy は次をすべて要求し、いずれかの違反で `PreflightError::PluginStateQuality` により export を拒否する。

1. evidence の `processor_id` に重複がない。
2. project の全 processor に対し、exactly one の evidence record が存在する。件数一致ではなく processor identity による coverage であり、project に存在しない processor を名指す record も拒否する。
3. 各 record が `exact_eligible()` である。`Captured` + `Quiescent`/`Coordinated` + exact-restorable external dependency evidence のみが exact であり、`BestEffort`、`Unsupported`、`Failed`、unknown/non-exact dependency evidence は拒否する。
4. `Captured` record が capture-time binding を持つ。binding 不在の exact claim は stale かどうかを証明できないため拒否する。
5. project 側 processor binding が `ProcessorBinding::Resolved(plugin)` であり、evidence binding の `descriptor`/`version`/`capability_revision` が `PluginRef` の authored identity と一致する。`Unresolved` binding、version ズレ、capability revision ズレは stale evidence として拒否する。

binding 照合は authored identity（descriptor/version/capability_revision）に限定する。`host_runtime_instance` と `graph_generation` は揮発性の runtime 事実であり、restore admission と同じく acoustic identity 判定には使わない。

## 範囲外

本 slice は evidence の構造化と offline recipe gate のみを行う。render graph への plugin 実体化、blob bytes の preflight 時点検証、state の実際の適用、RCP-01 resolver への wiring、app 側の recipe 構築は対象外である。`synvelis-render` 内の RCP-01 用 `PluginStateEvidence { digest, quality }`（`dependency.rs`）は別型であり、本 slice の project 側 `PluginStateEvidence` と混同しない。
