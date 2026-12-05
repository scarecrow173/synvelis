---
id: "IMPL-036Rt05FvAbGt2dPu7xCiQr"
type: "impl"
status: "approved"
title: "RCP-05 BranchRenderView implementation record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/designs/rcp-05-branch-render-view.md"
  implements:
    - "docs/designs/rcp-05-branch-render-view.md"
---

# RCP-05 BranchRenderView implementation record

## 実装

### `crates/synvelis-render/src/artifact/lookup.rs`

- `BranchRenderAuthority`: project id、caller 観測 live revision、variant set、branch、branch revision、payload digestを保持する authority provenance。hash recipe identity には入れない。
- `BranchRenderContextIdentity`: canonical scope digest/shared-context digestのみを保持する acoustic identity。
- `BranchRenderProjectionRequest`: boundary、temporal、renderer、output、evidence environment、live revision、intended use、requested span、required ports、trust scope、schema versionsを caller supplied input として受ける。
- `BranchArtifactReferenceState`: artifact id と全 `ReferenceRecord` を保持する。reference は GC root evidence であり validity proof ではない。
- `BranchRenderCoverage`: `Exact`、`Preview`、`NotCovered` を typed に分け、best candidate artifact/rejection evidence を保持する。
- `BranchArtifactProjection`: `RecipeUnknown`、`RecipeUnsupported`、`Evaluated` の三分。`Unknown`/`Unsupported` では artifact lookup を行わない。
- `BranchRenderView`: authority/context/boundary/recipe/artifact projection を一つの read-only typed data として返す。
- `BranchRenderProjectionError`: input resolution failure と store read failure を区別する。recipe/artifactの negative state は error ではなく data。
- `resolve_branch_render_view`: `resolve_render_project` → `resolve_recipe` → `lookup` → `references` → coverage derivation をこの順で読み取る。publish/attach/release/pend/sweep/project mutation は行わない。

### `crates/synvelis-render/src/artifact/mod.rs`

- 上記 public projection type/function を artifact module 公開面へ追加した。`crates/synvelis-render/src/lib.rs` は未変更。

### tests

- `crates/synvelis-project/tests/rcp05_branch_render.rs`: project-side pin の authority/acoustic 分離、scoped edit isolation、Undo/Redo/Save/Reload再解決、missing payload fail-closed、read-only oracle。
- `crates/synvelis-render/tests/rcp05_branch_render.rs`: fork shared key/artifact、scoped edit invalidation、shared upstream edit invalidation、Undo/Redo/Save/Reload再解決、Active/Pending/Released GC lifecycle、negative coverage/corrupt oracle、adopt one CAS/read-only oracle。

## 変更しなかったもの

- `synvelis-project` production code。既存 `resolve_render_project`/`BranchRenderPin` が必要な project-side seam を満たしていた。
- `crates/synvelis-project/src/lib.rs`、`crates/synvelis-workspace/src/lib.rs`、`crates/synvelis-render/src/lib.rs`、`Cargo.lock`、依存宣言。
- `synvelis-workspace` production/test と `render_dispatch.rs`。GUI consumer がなく、typed projection の再投影は責務重複と判断した。
- recipe key layout、`RecipeBranchPin` hashed identity、artifact manifest schema、`ArtifactReference` serialized representation、GC keep policy。
