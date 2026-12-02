---
id: "IMPL-Cb06StripRenderCacheIr01"
type: "impl"
status: "approved"
title: "CB-06 Strip render cache identity — implementation record"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/283"
---

# CB-06 Strip render cache identity — implementation record

`crates/synvelis-render/tests/cb06_strip_render.rs` を新設し、StripFields candidate branch を実 `StripFieldsAdapter`・`RenderBranchTarget`・`resolve_render_project`・`resolve_recipe`・verified artifact publish/lookup に通す headless integration fixture を追加した。fixture は track strip、insert processor、return bus、send、bus→master main route、key strip→processor sidechain feed、seeded fader/send-level target を project op で構築する。

追加した検証は 7 件である。branch pin/payload/schema/reference 再検証、scope 内編集と foreign/live 非変化、mask 相応の boundary inventory と cross-scope rewire 拒否、verified artifact reuse/stale/missing、send/sidechain closure の temporal invalidation、shared sidechain upstream の双方 branch key propagation、bus-owned strip scope の同一 identity contract を固定した。

診断の結果、これらの invariant は現行 main の `render_input.rs`/`variant/strip.rs`/`variant/scope.rs`/`recipe.rs`/`dependency.rs`/`invalidation.rs`/`artifact/lookup.rs` で既に満たされていた。したがって production source の変更はなく、RCP-01/RCP-07 や `cb06_strip_fields.rs` の既存 test も変更していない。Adopt 1 CAS/Undo・gateway commit-gate は既存 main 実装を前提とし、本 slice では render 解決と cache identity の read path に限定した。

検証結果は `evidence/sv283/strip-render-cache-verification.md`、判断と non-claims は `evidence/sv283/strip-render-cache.md` に記録する。docs index は編集していない。
