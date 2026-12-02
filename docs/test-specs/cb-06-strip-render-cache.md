---
id: "TSPEC-Cb06StripRenderCache01"
type: "test-spec"
status: "approved"
title: "CB-06 Strip render cache identity — headless test specification"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/283"
---

# CB-06 Strip render cache identity — headless test specification

## Purpose

`crates/synvelis-render/tests/cb06_strip_render.rs` が固定する oracle を定義する。対象は render recipe/cache identity の headless contract であり、実 PCM render、RT render、実 plugin、GUI の Pass ではない。

## Cases

| case | oracle |
| --- | --- |
| `cb_strip_rcp01_branch_pin_revalidates_payload_schema_and_reference` | captured candidate が payload digest/schema/reference を再検証し、effective project に scope 編集だけを反映する。corrupt payload、schema 不一致、未知 branch は typed error。 |
| `cb_strip_rcp02_scoped_edit_moves_candidate_recipe_not_live_or_foreign_strip` | scope 内 fader 編集で candidate recipe key と closure digest が変わり、adopted/live key、live project、foreign key-strip target digest が不変。 |
| `cb_strip_rcp03_boundary_inventory_is_typed_and_cross_scope_rewire_is_rejected` | full/narrow mask で Send/Main/Sidechain boundary inventory が mask 相対に型付き列挙され、外部 sidechain feed や foreign strip target の編集が `Unsupported`/`ScopeViolation` で拒否される。 |
| `cb_strip_rcp04_verified_artifact_reuse_and_stale_are_recipe_typed` | verified publish 済み artifact が同一 semantics/no-op revision-only resolution で Exact eligible、意味差 edit で旧 key は Stale、新 key は Missing。Exact/Preview の偽装なし。 |
| `cb_strip_rcp05_send_sidechain_closure_drives_temporal_invalidation_fail_closed` | SendConfig と key strip/sidechain edge が closure に入り、send object の interval edit が dirty interval を生じ、closure 外 object は invalidation を起こさない。 |
| `cb_strip_rcp06_shared_sidechain_upstream_moves_both_branch_keys_together` | scope 外だが sidechain 依存にある key strip の live 編集が candidate/adopted 双方の key を同じ値へ動かし、scope digest 自体は変えない。 |
| `cb_strip_rcp07_bus_strip_scope_uses_same_render_identity_contract` | bus-owned strip scope でも同じ pin/recipe identity contract が成立し、candidate 内 bus fader 編集だけが bus branch key を動かし live/adopted は不変。 |

## Non-goals

- `RecipeKey` 一致を bit-identical PCM の証明としない。
- artifact lookup の `EligibleExact` を実 render 実行の成功と読み替えない。
- unsafe cutset、missing/unverified artifact、旧 recipe artifact を Exact/Preview として提示しない。
- RT/PCM/plugin/GUI/3OS は NotRun または Unsupported として evidence に残す。
