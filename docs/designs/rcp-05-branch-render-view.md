---
id: "DESIGN-036Rt05BrWxCp8zLq3tYeMn"
type: "design"
status: "approved"
lifecycle: "current"
title: "RCP-05 BranchRenderView 設計 — artifact lookup 境界の read-only projection"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/specs/rcp-05-branch-render-view.md"
  realizes:
    - "docs/specs/rcp-05-branch-render-view.md"
---

# RCP-05 BranchRenderView 設計

## Context

main `031cbc46` には `resolve_render_project` の branch verify/compose、`BranchRenderPin`、`RecipeBranchPin`、artifact store/lookup/GC が既にあった。不足していたのは、これらを一つの read-only typed view として解決し、coverage と reference state を authoritative lookup vocabulary と分離して返す seam である。本 design は既存契約を再実装せず、render crate の artifact lookup 境界へ additive に projection を置く。

## Decisions

### D1: 配置は `synvelis-render::artifact::lookup`

`resolve_branch_render_view` を `crates/synvelis-render/src/artifact/lookup.rs` に置き、`artifact/mod.rs` から公開する。project crate は render crate へ依存しないため、`synvelis-project` には recipe/artifact 型を置かない。project 側の既存 `BranchRenderPin`/`resolve_render_project` が不足していなかったので、project production code は変更しない。

### D2: authority/context/recipe/artifact を別フィールドにする

`BranchRenderView` は次を持つ。

- `authority: BranchRenderAuthority` — project id、live revision、variant set、branch、branch revision、payload digest。
- `context: BranchRenderContextIdentity` — scope digest/shared-context digest。
- `boundary: RenderBoundary` — caller supplied boundary の写し。
- `recipe: RecipeResolution` — fresh resolution。`Unknown`/`Unsupported` は値として保持する。
- `artifact: BranchArtifactProjection` — `RecipeUnknown`/`RecipeUnsupported`/`Evaluated` の三分。

これにより provenance/authority pin を hashed acoustic identity と混同しない。

### D3: recipe は既存 `resolve_recipe` を一度だけ呼ぶ

composed project は `resolve_render_project` に任せ、別合成ロジックを作らない。`RecipeBranchPin` には pin の scope/shared digestだけを渡す。live revision、branch id、branch revision、payload digestは `ResolutionProvenance` に入れるが hash に入れない。schema version は caller supplied request field から既存 recipe target へ渡す。

### D4: artifact lookup は authoritative `lookup` のみ

`Resolved` の場合だけ `CacheLookup` を構成して既存 `lookup` を呼ぶ。span/ports/compatibility/access/reproducibility/codec の fitness、current recipe key mismatch、quarantine/corrupt/missing の判断を再実装しない。`Unknown`/`Unsupported` recipe では key が存在しないので lookup しない。

### D5: reference state は evidence であり validity ではない

`BranchArtifactReferenceState` は candidate artifact id と全 `ReferenceRecord` を保持する。`Active`/`Pending`/`Released` をそのまま返し、reference の有無で Exact/Valid を決めない。`Pending` は reachability unknown であり、GC の保持側契約は変えない。

### D6: coverage は lookup outcome から派生した別型

`BranchRenderCoverage` は `Exact { artifact }`、`Preview { artifact, exact_rejection }`、`NotCovered { artifact, rejection }`。best candidate の `FitRejection` を evidence として残す。`Preview` の `exact_rejection == None` は caller が Preview use を要求した場合もあり得るため、それだけを preview-only の証明と見なさない。coverage は existence ではなく request fitness への回答である。

### D7: workspace adapter/render_dispatch は作らない

GUI を作らない本 slice では、render crate の typed projection が既に display へ落とせる語彙を保持しており、workspace 側で再投影すると責務が重複する。`BranchRenderView` を dispatch action へ露出する必要もない。したがって `synvelis-workspace` production/test、`render_dispatch.rs` は未変更とし、この判断を PR/evidence に記録する。

### D8: conservative invalidation は変えない

shared-context digest は既存の保守的 fingerprint であり、semantic closure precision を本 slice で広げない。unrelated branch precision を identity contract を変えずに実現できないため、本 slice は dependent branch の invalidation と branch-internal isolation を検証し、precision 不足を残件として記録する。

## Failure model

projection 自体の failure は `BranchRenderProjectionError::Input`（branch resolve fail-closed）または `Store`（artifact read failure）。recipe の `Unknown`/`Unsupported`、artifact の Stale/Corrupt/Missing/Denied/Unknown/Unsupported は error ではなく typed data である。corrupt pin や読み取り不能を空 view や valid view に変換しない。
