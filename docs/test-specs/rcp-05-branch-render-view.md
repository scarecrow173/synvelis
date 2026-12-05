---
id: "TSPEC-036Rt05CsXyDq9aMr4uZfNo"
type: "test-spec"
status: "approved"
title: "RCP-05 BranchRenderView fixture matrix"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
  derives-from:
    - "docs/specs/rcp-05-branch-render-view.md"
    - "docs/designs/rcp-05-branch-render-view.md"
  verifies:
    - "docs/specs/rcp-05-branch-render-view.md"
    - "docs/designs/rcp-05-branch-render-view.md"
---

# RCP-05 BranchRenderView fixture matrix

## Purpose

BranchRenderView が authority pin、acoustic context identity、boundary、fresh recipe、artifact lookup/reference state、validity、coverage を read-only に一貫解決することを headless test で保証する。これらの pass は GUI、実 plugin、実 OS、RT、実 PCM、consumer acceptance の pass を意味しない。

## Project-level pin — `crates/synvelis-project/tests/rcp05_branch_render.rs`

| test | oracle |
| --- | --- |
| `rcp05_project_fork_pin_shares_acoustic_identity_but_not_authority` | fork 直後 adopted/candidate の scope/shared digest が一致し、branch id/payload digest の authority は区別できる。pin 解決は project/branch store を変えない。 |
| `rcp05_project_scoped_edit_moves_target_scope_only` | scoped edit で target scope digest のみ変わり、target shared context、sibling scope/shared、live clips/sources は不変。 |
| `rcp05_project_undo_redo_save_reload_re_resolve_pin` | Undo で旧 pin、Redo で edited pin、Save/Reload で同じ payload/context digest を再解決する。保存 derived state に依存しない。 |
| `rcp05_project_missing_branch_payload_fails_closed_after_reload` | reload 後に payload store へ payload がない場合、`RenderInputError::Corrupt` で fail-closed。 |
| `rcp05_project_pin_is_recomputed_not_saved_derived_state` | 同じ authority state の再解決が同じ digest を返し、解決自体が mutation しない。 |

## Render projection — `crates/synvelis-render/tests/rcp05_branch_render.rs`

| test | oracle |
| --- | --- |
| `rcp05_fork_shares_recipe_artifact_and_keeps_reference_states_typed` | fork 直後の2 branchで同じ `RecipeKey`・artifact id・Exact coverage。両 branch root を fixture が attachすると両方の `ReferenceRecord` が `Active` のまま見える。projection は read-only。 |
| `rcp05_scoped_edit_moves_only_target_and_old_artifact_is_not_exact` | target editで target key/context のみ変化し、旧 artifact は current Exact に流用されず Missing/NotCovered。sibling/live/PCM/source/project state は不変。 |
| `rcp05_shared_upstream_edit_moves_both_dependent_branches` | scoped外 clip editで adopted/candidate 両方の shared-context digest/recipe key が変わる。scope digestは変わらない。 |
| `rcp05_undo_redo_save_reload_re_resolve_same_authority_state` | Undo/Redo/Save/Reload で同じ authority stateから同じ key/artifact Exact を再解決する。Undo後の古い artifact は revisionだけで昇格しない。 |
| `rcp05_active_and_pending_roots_keep_gc_and_release_collects_by_contract` | `Active` root が残る限り grace 0 sweep で保持、片方 release後も他方 `Active`/`Pending` で保持、全 root release後の collect は契約どおり。artifact GC は project raw source digestに触れない。 |
| `rcp05_negative_oracles_never_promote_to_exact` | insufficient span は `FitRejection::InsufficientSpan`、quarantine/corruptは `LookupOutcome::Corrupt` と `NotCovered` であり Exact に昇格しない。 |
| `rcp05_adopt_is_single_cas_and_branch_pinned_reference_remains_resolvable` | adopt は exactly one project CAS であり、adopt後も branch-pinned artifact/reference は branch viewから再解決できる。runtime activation は対象外。 |

## Workspace adapter

workspace adapter は実装しない。typed projection が display 用に十分な語彙を保持し、GUI consumer がないため、synvelis-workspace で再投影すると検証済み authoritative vocabulary を重複させるだけである。したがって `mise run test synvelis-workspace --test rcp05_branch_render` は NotApplicable。`synvelis-workspace` package の check/lint/test は非退行 lane として実行する。

## Negative and read-only oracles

全 render projection test は、少なくとも artifact publish/attach/release/pend/sweep を fixture 側で行い、projection 呼び出し前後で `Project`、branch payload store、artifact manifest/blob/reference state が変わらないことを確認する。recipe `Unknown`/`Unsupported`、missing blob、remote share、VCS late attach、GUI/RT/実 PCM は本 slice では未実施または対象外として evidence に記録する。
