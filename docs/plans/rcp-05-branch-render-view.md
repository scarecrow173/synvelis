---
id: "PLAN-036Rt05DtYzEr0bNs5vAgOp"
type: "plan"
status: "approved"
title: "RCP-05 BranchRenderView implementation plan"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/designs/rcp-05-branch-render-view.md"
  derives-from:
    - "docs/designs/rcp-05-branch-render-view.md"
---

# RCP-05 BranchRenderView implementation plan

1. 最新 `origin/main`（`031cbc46cecb26fe9927901fd656f7ddf4eccbcb`）で既存被覆を診断し、RCP-01/02/07・CB-01/08 の recipe/store/branch plumbing を再実装しないことを確認する。
2. `synvelis-render::artifact::lookup` に read-only `BranchRenderView` projection と typed coverage/reference vocabulary を追加し、`artifact/mod.rs` から公開する。
3. project crate 側の不足がないことを確認し、production code は変更しない。root `lib.rs`、`Cargo.lock`、依存宣言、workspace production code、render dispatch は変更しない。
4. project-level pin test を新規 `crates/synvelis-project/tests/rcp05_branch_render.rs` に追加する。
5. render projection test を新規 `crates/synvelis-render/tests/rcp05_branch_render.rs` に追加し、fork/shared edit/scoped edit/Undo/Redo/Save/Reload/GC root/negative oracle/read-only oracle を検証する。
6. workspace adapter が不要な判断を設計・PR・evidence に記録し、workspace test file は作らない。workspace package の check/lint/test は非退行 lane として実行する。
7. 正規 mise lane（fmt-check/check/lint/test、RCP-01/02/07 非退行、test-project-real-fs、test-rt、check-headless-deps、prek）を実行し、結果を `evidence/sv294/` に記録する。失敗は scope 内なら修正し、scope 外なら evidence 付きで報告する。
8. docs chain を日本語で整備する。docs index/README は更新しない。
9. branch `feat/294-rcp05-branch-render` を push し、`Refs #294`（close keyword なし）の PR を作る。

## 検証計画

正規証拠は mise task とし、cargo 直接実行は補助証拠と明記する。`*-full`、MSRV、3OS、実 Plugin/実 OS GUI/実 PCM/AudioLens/remote share/VCS provider lane は Daily/手動 Full CI または後続 gate へ委譲し NotRun/Deferred と記録する。headless pass を GUI/RT/consumer pass に昇格しない。
