---
id: "SPEC-Rcp05DependencyPrecision01"
type: "spec"
status: "approved"
lifecycle: "current"
title: "RCP-05 dependency precision — closure-based branch render identity"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/specs/rcp-05-branch-render-view.md"
---

# RCP-05 dependency precision

## Context

BranchRenderView projection（PR #860）は branch authority、recipe、artifact reference、coverage を read-only に解決できる。しかし project 側 `BranchRenderPin.shared_context_digest` は scope 外の全 semantic object を対象にする boundary-independent な保守 digest であり、render boundary に到達しない unrelated object の変更でも `RecipeKey` と artifact lookup を動かしていた。本 spec は synvelis#294 の partial slice として、typed semantic dependency closure に基づく precision identity の契約を定義する。RCP-BR-01/RCP-BR-02/RCP-BR-05 のうち、headless に示せる false-positive rejection、false-negative rejection、再解決だけを前進させる。

## Requirements

### R1: closure が precision の authority

render reuse/invalidation の authoritative identity は、requested render boundary から逆向きに構築した typed dependency closure から導く。closure に入らない shared object や branch context object の変更は、unaffected render reference の `RecipeKey`、precision context identity、`inputs_digest`、artifact lookup outcome、coverage を変えてはならない。closure に入る render-affecting object の変更は、必ず `RecipeKey` と precision context identity を変え、旧 artifact を current Exact coverage として再利用してはならない。

### R2: conservative provenance との分離

project 側 `BranchRenderPin.scope_digest` / `shared_context_digest` は、scope 内外の所有境界を観測する boundary-independent な保守 provenance として残す。render 側 `RecipeBranchPin` は既存の public contract どおりこれらを保持するが、canonical recipe key input では両方の conservative digestを空集合 fingerprint へ射影する。branch pin presence だけは branch/live cache namespace 区別のため残す。render-relevant な acoustic identity は typed closure と `inputs_digest` が authority として保持し、broad scope/shared digest を authoritative precision identity に使わない。

### R3: authority pin と acoustic identity の分離

variant set id、branch id、branch revision、payload digest、live revision、display name は authority provenance であり、それだけの差で `RecipeKey` を動かさない。逆に closure 内の acoustic/processing-condition 差を provenance 差と誤認して reuse しない。branch cache namespace と live namespace は既存 RCP-07 契約どおり区別するが、set/branch/revision/payload の値自体は key input にしない。

### R4: closure completeness と fail-closed

audio/event/control/parameter/sidechain/external media/transport/time mapping の dependency を closure vocabulary から落とさない。entity extraction に失敗する、recipe が `Unknown`/`Unsupported`、artifact が corrupt/unverified/missing/unsupported の場合は、valid/exact/unrelated へ昇格しない。closure membership が不明な object を unrelated とみなして除外しない。precision context の scope/shared partition に必要な scope membership を決定できない場合は、precision identityを捏造せず projection 自体を fail-closed に失敗させる。authority provenance（variant set/branch/revision/payload）の有無は recipe key の材料ではない。

### R5: temporal invalidation との一致

`classify_invalidation` は recipe closure を使う。closure 外の変更は dirty interval を持たず、closure 内で temporal extent が不明な変更は full invalidation へ倒れる。recipe key/artifact identity precision と temporal invalidation precision は矛盾しない。

### R6: schema/version fail-closed

canonical key の derivation semantics は broad pin digest から closure authority へ変わるが、canonical byte encoding/layout/ordering は変えない。したがって `RECIPE_SCHEMA_VERSION` も `CANONICALIZATION_VERSION` も 1 のままとする。`CANONICALIZATION_VERSION` は encoding format の drift を検知する contract guard であり、format が byte 同一なら bump しない。precision 後の key は broad digest値ではなく射影 placeholder を使って導くため、pre-fix record を rewrite/migration せず、fresh precision key で broad-key recordを valid reuse へ昇格させない。`RecipeRecord::verify` は引き続き stored canonical bytes と version field を再検証し、schema/canonicalization/audio-semantics mismatchや collision injectionを fail-closed に拒否する。closure同一な artifact reuse は、射影后の同一 derivation rulesの下で keyが一致する場合にだけ許される。

### R7: read-only/non-interference

precision 解決は project、branch payload、artifact manifest/blob/reference、runtime publish/activation、VCS、remote share、GUI を変更しない。artifact reference は GC root evidence であり validity proof ではない。Project/Branch に artifact id、runtime NodeId、plan id、coverage verdict を永続化しない。

## Out of scope

RCP-BR-03/RCP-BR-04/RCP-BR-06 全体、runtime activation/publish、VCS late attach/provider write/stage/commit/push、remote share、GUI/GPUI、artifact blob の実 render、実 Plugin/実 OS/RT/PCM acceptance、Semantic Merge/Cherry-pick/Blend は本 slice の対象外である。
