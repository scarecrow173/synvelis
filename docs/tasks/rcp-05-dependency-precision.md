---
id: "TASK-Rcp05DependencyPrecision01"
type: "task"
status: "approved"
title: "RCP-05 dependency precision tasks"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/plans/rcp-05-dependency-precision.md"
  derives-from:
    - "docs/plans/rcp-05-dependency-precision.md"
---

# RCP-05 dependency precision tasks

## 完了

- [x] 最新 main の既存 RCP-01/02/05/07 と project pin を診断し、broad scope/shared digest が recipe key/artifact lookup の false-positive 原因であることを確定した。
- [x] project-side pin を conservative provenance として残し、canonical key input では broad scope/shared digestを射影して typed closureを authoritative acoustic identityにする設計を確定した。
- [x] `synvelis_project::variant::scope_objects` を additive public API へ昇格した。root `lib.rs` と `Cargo.lock` は未変更。
- [x] `RenderRecipeV1::canonical_bytes` が branch pinの broad `scope_digest` / `shared_context_digest` を空集合 fingerprintへ射影し、closure外 unrelated editが keyを動かさないようにした。
- [x] `CANONICALIZATION_VERSION` は encoding/layout不変のため 1 に維持し、derivation semantics変更・migrationしない方針・closure同一 reuseの安全根拠を docs/evidenceへ明示した。
- [x] `BranchRenderContextIdentity` を closure partition precision identityへ再定義し、Unknown/Unsupported で `None` にした。
- [x] false-positive（closure外 unrelated shared source）、false-negative（closure内 shared fader/control）、read-only、temporal invalidation整合 oracleを追加した。
- [x] project test に conservative broad digestが unrelated objectを観測することの oracleを追加した。
- [x] docs chain を作成した。docs index は未同期のまま。

## 検証タスク

- [x] `mise run test synvelis-render --test rcp05_branch_render`
- [x] `mise run test synvelis-render --test rcp01_recipe`
- [x] `mise run test synvelis-render --test rcp07_gate`
- [x] `mise run test synvelis-project --test rcp05_branch_render`
- [x] 残りの canonical lane 最終実行と `evidence/sv294/` 作成
- [ ] push・PR 作成・worker_done

## 残件（slice 完了時点）

- RCP-BR-03/RCP-BR-04/RCP-BR-06、Adopt runtime activation/publish、VCS late attach workflow、remote share receiver reevaluation、GUI/GPUI、実 plugin/実 OS/RT/PCM acceptance、semantic merge/cherry-pick/blend、artifact blob 実 render。
- closure の object granularity より細かい field-level precision（例: routing singleton 内の無関係 field差）は本 slice では扱わない。
- docs index は Coordinator が統合時に整備する。
