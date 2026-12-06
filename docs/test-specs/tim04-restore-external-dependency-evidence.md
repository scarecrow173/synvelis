---
id: "TSPEC-Tim04RestoreExternalDependencyEvidence01"
type: "test-spec"
status: "approved"
title: "TIM-04 restore external dependency evidence and admission test spec"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/tim04-restore-external-dependency-evidence.md"
    - "docs/designs/tim04-restore-external-dependency-evidence.md"
---

# TIM-04 restore external dependency evidence and admission test spec

## Purpose

plugin-state capture/manifest/restore admission が external dependency evidence を typed に保持し、Strict restore fail-closed、Standard conditional continuation、Recipe/Eligibility handoff、player honest unknown、render projection non-promotionを満たすことを検証する。driver は headless mock port/store であり、real ABI fixture、外部プロセス、GUI には依存しない。

## Rules

- R1: capture→save manifest roundtrip で `Pinned`、`SelfContained`、`Unpinned`、`Unknown` が typed に保存・復元され、文字列や boolean へ潰れない。
- R2: schema v1 で dependency field を欠く legacy bytesは `Unknown` として読む。`Unknown` の serialization は省略され、evidence-free bytesの表現を変えない。
- R3: Strict restore は `Unknown`、empty inventory、pin `Unknown`、`Unpinned`、`Live`、`Unresolvable` を whole-manifest admission rejectionにし、最初の `PluginStatePort::restore` 呼び出しを 0 件に保つ。
- R4: 複数 processorの一方だけが non-exactでも、他 processorへの partial mutationがない。rejection reasonは typed に区別する。
- R5: Strict restore は `SelfContained` または非空 all-pinned inventoryと既存 quality/coverage/duplicate/count/identity/blob admissionを満たす manifestだけを通し、verified blob bytesを pluginへ届ける。
- R6: Standard restore は non-exact dependency evidenceでも既存 conditional per-record semanticsに従って byte applyを継続し、typed evidenceを receiptへ残す。`Restored`を exact/BitExactへ格上げしない。
- R7: legacy schema v1 manifestは Strictでは `EvidenceUnknown` rejection、Standardでは conditional restore + `Unknown` receiptになる。
- R8: blob corrupt/missing、store denial、Unsupported/NotCaptured、missing_states、identity rebind、duplicate/count/coverage admissionは非回帰である。
- R9: player adapterは dependency evidence APIのない fixtureで `Unknown`を返し、`SelfContained`/`Pinned`を捏造しない。
- R10: `recipe_eligibility` は `plugin_state` の evidence modelを consumerとして使い、unpinned/unknown assetや non-exact dependency evidenceを exact evidenceにしない。
- R11: render projectionは external dependency uncertaintyを exact recipe evidenceへ昇格させない。
- R12: RT callback/state-save pathから filesystem IOを追加しない。

## Cases

| case | driver/oracle |
| --- | --- |
| schema roundtrip and absence | `plugin_state.rs::external_dependency_evidence_schema_v1_roundtrip_and_absence_is_unknown` — typed roundtrip、unknown省略、legacy absence=`Unknown` |
| Strict non-exact matrix | `plugin_state.rs::strict_restore_rejects_non_exact_external_dependency_before_any_restore` — unknown/empty/pin-unknown/unpinned/live/unresolvable、restore call 0 |
| Strict positive pinned inventory | `plugin_state.rs::strict_restore_accepts_pinned_inventory_and_restores_verified_bytes` — verified bytes到達 |
| Standard downgrade receipt | `plugin_state.rs::standard_restore_continues_non_exact_dependency_with_typed_receipt` — `Restored` + unpinned evidence保持 |
| legacy schema v1 | `plugin_state.rs::legacy_manifest_without_dependency_evidence_is_unknown_in_strict_and_standard` — Strict reject、Standard typed unknown receipt |
| existing admission非回帰 | 既存 `plugin_state` 41 tests、blob/store/identity/coverage matrix |
| player honest unknown | `tim04_plugin_state.rs::capture_while_processing_is_best_effort` — adapter evidence=`Unknown` |
| recipe consumer | `recipe_eligibility.rs` 6 tests — pinned positive、non-pinned negative、構造不整合 input error |
| render non-promotion | `tim04_rcp01_state_projection.rs::non_exact_external_dependency_projection_is_unknown_not_exact` — `CapturedWithNonExactDependencies`、recipe `PluginStateUnknown` |

## Evidence schema

machine-readable evidenceは `evidence/sv128/tim04_restore_external_dependency_evidence.jsonl` とする。各行は `case`、`driver`、`verdict`、`detail`、`observed`、`environment` を持ち、`Pass`/`Fail`/`NotRun`/`Unsupported`/`InfrastructureFailure`を区別する。人間向けsummaryは `evidence/sv128/tim04-restore-external-dependency-evidence.md` に記録する。

## Verification lanes

canonical laneは次のとおりであり、cargo直接実行は補助証拠と区別する。

```sh
mise run fmt-check
mise run check synvelis-project
mise run lint synvelis-project
mise run test synvelis-project --test plugin_state
mise run test synvelis-project --test recipe_eligibility
mise run test synvelis-project
mise run check synvelis-player
mise run lint synvelis-player
mise run test synvelis-player --test tim04_plugin_state
mise run check synvelis-render
mise run test-project-real-fs
mise run test-rt
mise run check-headless-deps
```

`*-full`、Feature Matrix、MSRV、3OS横断、GUI/EXT-L3、real ABI laneは本 sliceの日常必須検証に含めない。ローカル検証は変更範囲の検証であり、merge後の main SHA に対する統合検証とは区別する。headless Passを実 plugin ABI、Windows virtual-first製品受入、3OS final acceptanceのPassと読み替えない。
