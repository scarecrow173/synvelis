---
id: "TSPEC-Rcp05DependencyPrecision01"
type: "test-spec"
status: "approved"
title: "RCP-05 dependency precision fixture matrix"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
  derives-from:
    - "docs/specs/rcp-05-dependency-precision.md"
    - "docs/designs/rcp-05-dependency-precision.md"
  verifies:
    - "docs/specs/rcp-05-dependency-precision.md"
    - "docs/designs/rcp-05-dependency-precision.md"
---

# RCP-05 dependency precision fixture matrix

## Purpose

dependency precision が false-positive（closure外変更による過剰失効）と false-negative（closure内 render-affecting 変更の失効漏れ）の両方を拒否することを headless oracleで示す。pass は GUI、実 plugin、実 OS、RT、実 PCM、consumer acceptance の pass を意味しない。

## False-positive rejection

| test | oracle |
| --- | --- |
| `rcp05_closure_out_unrelated_shared_edit_preserves_key_lookup_and_invalidation` (`crates/synvelis-render/tests/rcp05_branch_render.rs`) | render boundary に接続しない unreferenced shared sourceを作り、before/after 両方で `recipe.closure.nodes` にないことを確認する。source state editで serialized broad `shared_context_digest` が変わることを確認した上で、`RecipeKey`、precision context、`inputs_digest` が同じであり、publish済み artifactが `EligibleExact`/Exact coverageのまま。`classify_invalidation` は affected/dirty/full を作らない。live revisionの authority差は keyに入らない。 |
| `rec01_display_rename_and_insertion_order_do_not_move_key` / `rec05_revision_only_change_does_not_invalidate` (`rcp01_recipe.rs`) | display-only/authority-only差が keyを動かさない既存契約の非退行。 |

## False-negative rejection

| test | oracle |
| --- | --- |
| `rcp05_closure_control_edit_invalidates_key_exact_reuse_and_temporal_plan` (`rcp05_branch_render.rs`) | render closureに存在することを確認した strip fader `ParameterTarget` を変更すると、precision context/`inputs_digest`/`RecipeKey` が変わり、旧 artifact は current Exact に流用されず `Missing`/`NotCovered`。unknown temporal extent は full invalidationへ倒れる。positive evidence kind は control/parameter。 |
| `rcp05_shared_upstream_edit_moves_both_dependent_branches` | closure内 shared clip editで両 dependent branchの precision context/keyが変わり、serialized scope ownership pinは変わらない。 |
| `rcp05_scoped_edit_moves_only_target_and_old_artifact_is_not_exact` | target scoped editで targetのみ変わり、sibling/liveは不変という RCP-BR-01 isolationの非退行。 |

## Fail-closed/version/read-only

| test | oracle |
| --- | --- |
| `rec05_conservative_branch_pin_digests_are_not_key_input` (`rcp01_recipe.rs`) | serialized broad `scope_digest` / `shared_context_digest` を変更しても canonical keyが変わらず、branch pin presenceを除くと live namespace側へ keyが変わる。closureが acoustic precision authorityであり、pin presenceだけが cache namespaceを区別することを示す。 |
| `cb_strip_rcp01_branch_pin_revalidates_payload_schema_and_reference` / `cb_strip_rcp06_shared_sidechain_upstream_moves_both_branch_keys_together` (`cb06_strip_render.rs`) | serialized `RecipeBranchPin` が project pin contractを保ち、shared sidechain closureで両 branch keyが動く既存 public contractの非退行。canonical key inputだけが broad digestを射影し、serialized pin contractを壊さないことを示す。 |
| `rec06_record_verify_and_collision_fail_closed` (`rcp01_recipe.rs`) | schema/canonicalization version mismatch、hash collision、unknown current resolutionは `Unknown`/errorへ倒れ、stored canonical bytesを別 version rulesで silent reuseしない。 |
| `rec02_*` / `rec03_closure_covers_signal_and_unrelated_subgraph_isolated` | missing/degraded plugin state、unpinned/weak external asset、unverified source、live clock、closure completeness/unrelated subgraph isolationの既存 fail-closed oracleの非退行。 |
| render projection tests全般 | projection前後で project、branch payload store、artifact manifest/blob/reference stateが変わらない。 |

## Project adapter oracle

| test | oracle |
| --- | --- |
| `rcp05_project_conservative_shared_digest_observes_unrelated_object` (`crates/synvelis-project/tests/rcp05_branch_render.rs`) | project-side broad shared-context digestは closureを知らず unrelated objectの変更も観測する。これは precision identityではなく conservative provenanceであることの証拠。render側のfalse-positive testと組で分離を示す。 |
| 既存 `rcp05_project_*` | captured payload verify、scoped edit isolation、Undo/Redo/Save/Reload再解決、missing payload fail-closed、read-onlyの非退行。 |

## 非退行 lane

`rcp02_artifact` は artifact lookup/reference/GC/publish fail-closed、`rcp07_gate` は branch/live cache namespace、recipe key cache identity、closure invalidation、artifact eligibilityの非退行証拠とする。`cb06_strip_render` は sidechain/strip closureと payload schema/reference fail-closedの補強証拠とする。
