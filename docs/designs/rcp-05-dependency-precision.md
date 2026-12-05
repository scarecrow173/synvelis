---
id: "DESIGN-Rcp05DependencyPrecision01"
type: "design"
status: "approved"
lifecycle: "current"
title: "RCP-05 dependency precision 設計 — closure authority と canonical projection"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/specs/rcp-05-dependency-precision.md"
  realizes:
    - "docs/specs/rcp-05-dependency-precision.md"
---

# RCP-05 dependency precision 設計

## Context

診断時点の main では `RecipeBranchPin` が project 側 broad scope/shared digest をそのまま canonical recipe key input にしていた。`invalidation.rs` は既に closure 外変更を dirty にしない一方、recipe/artifact identity は broad digest で過剰失効していた。責務の根幹は、broad digestが key inputになる限り closure precisionを重ねても過剰失効が残る一方、既存 `cb06`/`rcp07` laneは `RecipeBranchPin` の shapeと scoped cache namespaceを public contractとして要求することにある。したがって serialized pinの互換性を保ちつつ、canonical key inputだけを closure authorityへ寄せる。

## Decisions

### D1: project pin は conservative provenance として残す

`BranchRenderPin` の shape と計算は変えない。`scope_digest`/`shared_context_digest` は scope 内外の全対象 object を canonical fingerprint する boundary-independent provenance であることを doc comment で明示する。これにより Undo/Redo/Save/Reload、captured payload verify、adopt staleness など project-side contract を狭めない。

### D2: `scope_objects` を additive public API にする

closure node を scope/shared に partition するには ownership set が必要である。`synvelis_project::variant::scope_objects` は既に単一 authority だったため、重複実装せず `pub` へ昇格し、`variant/mod.rs` から re-export した。root `lib.rs` は変更しない。

### D3: canonical key input では broad pin digest を射影する

`RecipeTarget.branch` には project adapterが検証した `scope_digest`/`shared_context_digest` を既存どおり保持する。これは payload/schema/reference を再検証する public contract（`cb06`）を壊さないためである。一方、`RenderRecipeV1::canonical_bytes` は cloneした canonical projectionで `scope_digest` / `shared_context_digest` を空集合 fingerprint（`canonical_fingerprint` の empty inputと同じ `sha256("")`）へ置き換える。したがって broad digestは serialized evidence/provenanceとして残るが、recipe keyの precision authorityではない。

render-relevant objectと typed edgeは closure自体および `inputs_digest` に入る。closure内 editは closure serialized contentと `inputs_digest` を変えるため必ず keyを動かし、closure外 unrelated editはどちらも変えない。branch pinは `Some` のまま残るため branch/live cache namespace（`rcp07`）を維持しつつ、digest値は残さない。pin全体を外す中間案とは異なり、liveとbranchが同一 keyへ collapseしない。

### D4: derivation semantics と encoding format versionを分ける

canonical key の derivation semantics は変わる。broad fingerprintを key inputへ使う代わりに、serialized pinを残したまま canonical projectionで digest fieldsを空集合 fingerprintへ正規化し、render-relevant acoustic identityを typed closure/`inputs_digest` に委譲する。一方で canonical byte の field layout、ordering、encoding rulesは変えない。既存 `tim04` contractは `CANONICALIZATION_VERSION` を encoding format drift guardとして 1 に固定しており、formatが byte同一なら bump自体が虚偽表示になるため、schema/canonicalization versionは両方 1 に据え置く。

version据置きの安全性は migrationしないことに依存する。pre-fix recordの stored canonical bytesを新規則へ書き換えず、fresh precision keyで broad-key recordを exactへ昇格させない。射影后の新しい derivationでは、broad digestではなく closure同一性が key一致条件になる。closureが同一なら artifact blobの入力因果は同じであり、closure内 render-affecting editでは closure serialized content/`inputs_digest` が変わるため keyも変わる。この意味で closure同一な reuseは安全であり、closure外差だけの旧 artifact reuseは precision修正が意図する false-positive invalidation削減である。逆に closureに入るべき差を無視する under-invalidationがあれば positive oracleが key不変として失敗する。

### D5: BranchRenderView context は closure partition identity を返す

`BranchRenderContextIdentity` は recipe targetの broad pinではなく、projection境界で resolved recipe closureを scope-owned/shared-contextに partitionした digestを返す。ownership判定は `scope_objects` に寄せ、membership導出失敗は projection errorとして fail-closed にする。`Unknown`/`Unsupported` では precision identity を捏造できないため `None` とする。authority pin（branch id/revision/payload/live revision）は従来どおり `BranchRenderAuthority` / `ResolutionProvenance` に残し、context identityへ混入しない。

### D6: artifact lookup/cache は再実装しない

`lookup`、fitness、reference/GC、coverage の責務は既存 RCP-02/RCP-07 implementation に残す。precision は fresh `RecipeKey` が変わるべき時だけ変わり、変わらないべき時に同じ key へ到達することで Exact reuse を自然に回復する。lookup outcome を media bytesや reference だけで昇格させる経路は追加しない。

### D7: temporal invalidation は変更しない

`classify_invalidation` は既に closure membership で判断し、unknown extent を full invalidation へ倒す。今回は非退行 oracle を追加し、recipe/artifact identity と同じ closure を authority に使うことを確認するに留める。

## Failure model

closure extraction failure、missing/degraded plugin-state evidence、unpinned/weak external asset、live/unpinned clock、invalid/non-finite entity は `Unknown`/`Unsupported` の typed resolutionであり、partial closure や空 digestから valid-looking keyを作らない。precision contextの scope membershipを導出できない場合は projectionを失敗させ、推測した identityを返さない。artifact side の corrupt/missing/quarantine/insufficient span は従来どおり typed rejectionであり Exact へ昇格しない。
