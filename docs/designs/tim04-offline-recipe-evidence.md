---
id: "DESIGN-Sv128Tim04OfflineRecipeEvidence01"
type: "design"
status: "approved"
title: "sv128 TIM-04 offline recipe plugin-state evidence design"
created: "2026-12-10"
updated: "2026-12-11"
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

`synvelis-render` は offline export recipe とその preflight gate を所有する。公開契約 `ExportRequest.plugin_state` / `ExportReceipt.plugin_state` は main の aggregate `PluginStateRecipe { policy, evidence, manifest_digest }` をそのまま運び、field・型・構築・読み取りは凍結されている — additive API 維持のため shape を変更しない。per-processor evidence は `PluginStateEvidenceRecipe { policy, records: Vec<PluginStateEvidence>, manifest_digest }` として request の隣に運ぶ additive API であり、専用 entry point `export_with_plugin_state_evidence` / `export_with_host_and_plugin_state_evidence` が `EvidenceExportOutcome` / `EvidenceExportReceipt { export: ExportReceipt, plugin_state }` を返す。`records` が唯一の authoritative payload であり、集約 `PluginStateQualitySummary` は `summary()` が `records` から `PluginStateQualitySummary::of_evidence` で都度導出する — 集計を別途保持する mirror field は存在せず、公開 field の独立 mutation で evidence と集計が乖離することは構造的にありえない。一回の呼び出しが運べる plugin-state quality model は一つだけであり、evidence recipe と legacy `plugin_state` field の同時指定は preflight が拒否する — 二つの正本が一つの export で矛盾することはない。Legacy API と evidence-aware API は同一の Render Engine（`run`）を共有し、`EvidenceExportReceipt.export` は legacy entry point が返す receipt と同一である。

## Data shape

`PluginStateEvidence` は `PluginStateRecord` の recipe-facing projection である。`PluginStateEvidence::of_record` / `From<&PluginStateRecord>` が唯一の投影経路で、`PluginStateManifest::evidences` と `PluginStateReceipt::evidences` が manifest/receipt 全件を同じ規則で写す。`Unsupported`/`Failed` outcome は blob digest を型として持たないため、evidence が capture されなかった blob を捏造できない。

`PluginStateEvidenceRecipe` の構築経路は二つである。`from_save_receipt` は save receipt の `evidences()` と `manifest_digest` をそのまま運び、policy だけを呼び出し側が指定する。`from_manifest` は parse 済み manifest と content digest から同じ投影を行う。どちらも records を複製せず投影し、policy は recipe 消費側（offline export の要求 quality）の属性として保持する。集計 summary は constructor で充填せず `summary()` が records から都度導出するため、構築時点だけでなく生存期間全体で evidence と集計の乖離がありえない。

## Preflight gate

`preflight_static` は従来通り `ExportRequest.plugin_state` の aggregate `PluginStateRecipe` を `preflight_plugin_state` で検査する — この legacy 契約は変更しない。evidence-aware entry point は `preflight_static_with_plugin_state_evidence` を通り、まず evidence recipe と legacy field の同時指定を `PreflightError::PluginStateQuality` で拒否し（ambiguity fail-closed）、続いて `preflight_plugin_state_evidence` が policy を評価する。いずれの gate も destination へ一切触れる前、すなわち staging・publish の前に発火する。`Standard` policy は gate せず、receipt が evidence を verbatim に記録する。`Strict` policy は次をすべて要求し、いずれかの違反で export を拒否する。

1. `manifest_digest` が存在する — 公開 manifest に紐付かない evidence は blob を特定できず、exact-restorable を証明できない。
2. evidence の `processor_id` に重複がない。
3. 各 record の `project_revision` が render 対象 snapshot の `live_revision` と一致する — 別 revision で capture された state は rendered project を記述しない。
4. project の全 processor に対し、exactly one の evidence record が存在する。期待集合は evidence 自身ではなく `snapshot.project.routing.processors` から取る独立した正本であり、件数一致ではなく processor identity による coverage である。project に存在しない processor を名指す record も拒否する。processor を持たない project への空 records は vacuous pass せず、plugin 非使用 project の一律 reject も行わない。
5. 各 record が `exact_eligible()` である。`Captured` + `Quiescent`/`Coordinated` + exact-restorable external dependency evidence のみが exact であり、`BestEffort`、`Unsupported`、`Failed`、unknown/non-exact dependency evidence は拒否する。
6. `Captured` record が capture-time binding を持つ。binding 不在の exact claim は stale かどうかを証明できないため拒否する。
7. project 側 processor binding が `ProcessorBinding::Resolved(plugin)` であり、evidence binding の `descriptor`/`version`/`capability_revision` が `PluginRef` の authored identity と一致する。`Unresolved` binding、version ズレ、capability revision ズレは stale evidence として拒否する。

binding 照合は authored identity（descriptor/version/capability_revision）に限定する。`host_runtime_instance` と `graph_generation` は揮発性の runtime 事実であり、restore admission と同じく acoustic identity 判定には使わない。

## 範囲外

本 slice は evidence の構造化と offline recipe gate のみを行う。render graph への plugin 実体化、blob bytes の preflight 時点検証、state の実際の適用、RCP-01 resolver への wiring、app 側の recipe 構築は対象外である。`synvelis-render` 内の RCP-01 用 `PluginStateEvidence { digest, quality }`（`dependency.rs`）は別型であり、本 slice の project 側 `PluginStateEvidence` と混同しない。
