---
id: "IMPL-Rcp05DependencyPrecision01"
type: "impl"
status: "approved"
title: "RCP-05 dependency precision implementation record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/designs/rcp-05-dependency-precision.md"
  implements:
    - "docs/designs/rcp-05-dependency-precision.md"
---

# RCP-05 dependency precision implementation record

## 実装

### `crates/synvelis-project/src/render_input.rs`

- `BranchRenderPin.scope_digest` / `shared_context_digest` を boundary-independent な conservative provenance として明示した。計算や shape は変えていない。

### `crates/synvelis-project/src/variant/scope.rs` / `variant/mod.rs`

- scope ownership の単一 authority だった `scope_objects` を `pub` へ昇格し、`synvelis_project::variant::scope_objects` として公開した。root `lib.rs` は未変更。

### `crates/synvelis-render/src/dependency.rs`

- `RecipeRequest.branch` の conservative digest fieldsは canonical key inputから射影される provenanceであり、pin presenceだけが branch/live namespaceを区別することを明示した。dependency resolution自体の closure構築は変えていない。

### `crates/synvelis-render/src/recipe.rs`

- `RECIPE_SCHEMA_VERSION` / `CANONICALIZATION_VERSION` は 1 のまま維持した。canonical key derivation semanticsは変わるが、byte encoding/layout/orderingは変わらないため、encoding format guardを虚偽に bumpしない。
- `RenderRecipeV1::canonical_bytes` は canonical projectionで branch pinの `scope_digest` / `shared_context_digest` を空集合 fingerprintへ置き換える。serialized recipeには project pinを残しつつ、key authorityは typed closure/`inputs_digest` に寄せた。
- `RecipeBranchPin` の field contractを更新し、payload digestなど authority provenanceとの分離を明示した。

### `crates/synvelis-render/src/artifact/lookup.rs`

- `BranchRenderContextIdentity` を closure partition identityへ再定義し、`Option` にした。`Unknown`/`Unsupported` では `None`。
- projection境界で `scope_objects` と `canonical_fingerprint` を使い、resolved recipe closureを scope-owned/shared-contextに partitionする。membership導出失敗は projection errorで fail-closed とする。

### tests

- `crates/synvelis-render/tests/rcp05_branch_render.rs`: false-positive unrelated shared source、false-negative control/parameter target、artifact Exact reuse/non-reuse、temporal invalidation整合、read-only oracleを追加・更新した。
- `crates/synvelis-render/tests/rcp01_recipe.rs`: conservative pin digestが key inputでないこと、および old canonicalization version fail-closedを追加した。
- `crates/synvelis-project/tests/rcp05_branch_render.rs`: conservative broad shared digestが unrelated objectを観測することの oracleを追加した。

## 変更しなかったもの

- `crates/synvelis-project/src/lib.rs`、`crates/synvelis-render/src/lib.rs`、`crates/synvelis-workspace/src/lib.rs`、`Cargo.lock`、依存宣言。
- runtime activation/publish、VCS late attach/provider write/stage/commit/push、remote share、GUI/GPUI、artifact blob実render。
- `invalidation.rs` の temporal expansion rule。closure外をdirtyにしない既存責務は変えず、oracleで非退行を確認した。
