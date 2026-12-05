---
id: "TASK-036Rt05EuZaFs1cOt6wBhPq"
type: "task"
status: "approved"
title: "RCP-05 BranchRenderView tasks"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/plans/rcp-05-branch-render-view.md"
  derives-from:
    - "docs/plans/rcp-05-branch-render-view.md"
---

# RCP-05 BranchRenderView tasks

## 完了

- [x] 最新 main `031cbc46cecb26fe9927901fd656f7ddf4eccbcb` で既存 RCP-01/02/07・CB plumbing を診断し、recipe/store/lookup/GC/branch pin の重複実装を避けた。
- [x] `synvelis-render::artifact::lookup` に `resolve_branch_render_view` と typed view/reference/coverage vocabulary を追加した。
- [x] project crate production code・root `lib.rs`・`Cargo.lock`・依存宣言・workspace production code・`render_dispatch.rs` を変更しない判断を確定した。
- [x] `crates/synvelis-project/tests/rcp05_branch_render.rs`（5 tests）を追加した。
- [x] `crates/synvelis-render/tests/rcp05_branch_render.rs`（7 tests）を追加した。
- [x] workspace adapter/test file を作らない判断を test-spec/design に記録した。
- [x] docs chain（spec/design/plan/tasks/test-spec/ir/exp）を作成した。docs index は未同期のまま。

## 検証タスク

- [x] `mise run test synvelis-project --test rcp05_branch_render`
- [x] `mise run test synvelis-render --test rcp05_branch_render`
- [x] `mise run lint synvelis-render`
- [x] `mise run lint synvelis-project`
- [x] 残りの canonical lane 最終実行と `evidence/sv294/` 作成（`fmt-check` は Windows `os error 206` の InfrastructureFailure、他は Pass。詳細は evidence）
- [ ] push・PR 作成・worker_done

## 残件（slice 完了時点）

- Adopt runtime activation/publish、VCS late attach workflow、remote share receiver reevaluation、GUI/GPUI、実 plugin/実 OS/RT/PCM acceptance、semantic merge/cherry-pick/blend、artifact blob 実 render。
- shared-context digest は保守的であり、unrelated branch precision（semantic dependency closure に基づく最小 invalidation）は未解決。本 slice は identity contract を変えず、dependent branch invalidation と branch-internal isolationだけを検証する。
- docs index は Coordinator が統合時に整備する。
