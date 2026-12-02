---
id: "SPEC-Cb06StripRenderCache01"
type: "spec"
status: "approved"
title: "CB-06 Strip render cache identity — headless recipe/artifact contract"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/283"
---

# CB-06 Strip render cache identity — headless recipe/artifact contract

## Purpose

`VariantScope::StripFields` の candidate branch を `RenderBranchTarget` 経由で解決したとき、RCP-01 の canonical recipe・typed dependency closure・temporal invalidation・RCP-02 の verified artifact lookup が strip scope ownership と矛盾しないことを固定する。対象は Issue #283 の render cache identity headless slice であり、RT render orchestration、実 PCM render、実 plugin、GUI、Exact audition の受入は対象外である。

## Rules

- candidate payload は payload digest、schema version、branch reference を再検証してから effective project へ解決する。corrupt payload、schema 不一致、未知 branch は fail-closed の typed error とする。
- scope 内 strip 編集は candidate branch の recipe key と dependency closure に反映し、live/adopted branch、非対象 strip、共有 context の project truth を変更しない。
- branch 外だが render 依存に入る shared upstream（例: sidechain key strip）の変更は、candidate/adopted 双方の composed render key に伝播する。
- Send/Bus/Sidechain/Routing が upstream closure に入る場合は typed dependency edge/node として現れ、変更は影響 render を stale にする。closure に入らない object は invalidation を起こさない。over-invalidation は安全側として許容するが、unsafe cutset を Exact/Preview と偽装しない。
- 同一 semantics の再解決と no-op/revision-only 更新では recipe key を変えず、verified artifact lookup の型付き eligibility によって reuse する。意味差のある編集では旧 recipe key を Exact/Preview として再利用しない。
- `RecipeKey`・artifact content hash・eligibility は別概念であり、RecipeKey 一致を bit-identical PCM や Exact render 実行の証明として扱わない。

## Verification mapping

`crates/synvelis-render/tests/cb06_strip_render.rs` の 7 test が本仕様を検証する。結果は `evidence/sv283/strip-render-cache.md` と `evidence/sv283/strip-render-cache-verification.md` に記録する。
