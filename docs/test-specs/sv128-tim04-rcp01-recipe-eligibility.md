---
id: "TSPEC-Sv128Tim04Rcp01RecipeEligibility01"
type: "test-spec"
status: "approved"
title: "sv128 TIM-04 RCP-01 plugin-state Recipe/Eligibility typed seam test spec"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/sv128-tim04-rcp01-recipe-eligibility.md"
    - "docs/designs/sv128-tim04-rcp01-recipe-eligibility.md"
---

# sv128 TIM-04 RCP-01 plugin-state Recipe/Eligibility typed seam test spec

## Purpose

`synvelis-project` の typed seam が、plugin-state save/reload receipt と外部 asset pin 状態を fail-closed に分類し、`BestEffort`、blob-less outcome、unknown external asset から無根拠な exact evidence を作らないことを検証する。driver は `crates/synvelis-project/tests/recipe_eligibility.rs` であり、in-memory typed fixture のみを使う。real ABI fixture、外部プロセス、GUI には依存しない。

## Rules

- R1: `Coordinated`/`Quiescent` capture、同一 manifest に対する `Restored` reload、pinned external asset がそろった場合だけ exact evidence を返す。
- R2: `BestEffort` は blob digest が正しくても `PluginStateRecipeUnknown::CaptureNotExact` にとどまり、exact evidence に昇格しない。digest は evidence identity として保持するが、exact eligibility には使わない。
- R3: `Unsupported` と `CaptureFailed`/`Timeout`/`PermissionDenied`/`Crashed`/`Corrupt`/`Unavailable`/`Missing` の各 `Failed` kind は blob-less outcome として扱い、empty/zero/fake digest を作らず exact evidenceにしない。
- R4: exact quality captureでも、reload receipt 不在、`NotCaptured`、`NeedsRebind`、typed reload failure、store read failure、`Unsupported` reload の場合は exact evidenceにしない。unsupported capability と unknown failureを区別する。
- R5: 外部 asset が `Unknown`/`Unpinned`/`Unresolvable`/`Live` の場合は exact evidenceにしない。`Pinned` positive caseとの対比で unknown を成功へ読み替えないことを確認する。
- R6: quality summary mismatch、coverage mismatch、manifest identity欠損、save/reload manifest mismatch、duplicate processor、save に存在しない reload record、duplicate external asset reference は input error であり、空 evidence exact と混同しない。
- R7: 既存 `plugin_state`、`store_publish`、`head_cas` testを非退行とする。HEAD/readback/Indeterminate Publish reconcile、publish atomicity、restore admission の意味論を変えない。
- R8: seam は RT path、filesystem IO、real ABI host、offline render 実行に依存しない。
- R9: main 済みの `synvelis-render` persisted projection test は補助証拠として非退行を確認してよいが、lease 外の実装や canonical lane とはしない。

## Cases

| case | oracle |
| --- | --- |
| exact capture + restored reload + pinned assets | `RecipeExactEvidence` に processor digest/quality と asset digest が入る |
| `BestEffort` capture with correct digest | `CaptureNotExact` typed unknown。`Exact` entryなし |
| `Unsupported` capture | `CaptureUnsupported` typed unsupported。digest なし |
| every capture failure kind | `CaptureFailed { kind }` typed unknown。digest なし |
| missing reload | `ReloadMissing` typed unknown |
| non-restored reload outcomes | outcome 別の typed unknown/unsupported |
| unknown/unpinned/unresolvable/live external asset | pin状態別の typed unknown/unsupported |
| inconsistent receipt/input shape | `RecipeEligibilityInputError` |

## Evidence schema

machine-readable evidence は `evidence/sv128/tim04_rcp01_recipe_eligibility.jsonl` とする。各行は `case`、`driver`、`verdict`、`detail`、`observed`、`environment` を持ち、`Pass`/`Fail`/`NotRun`/`Unsupported`/`InfrastructureFailure` を区別する。人間向け summary は `evidence/sv128/tim04-rcp01-recipe-eligibility.md` に記録する。

## Verification lanes

canonical lane は次のとおりであり、cargo 直接実行は補助証拠と区別する。

```sh
mise run fmt-check
mise run check synvelis-project
mise run lint synvelis-project
mise run test synvelis-project --test plugin_state
mise run test synvelis-project --test store_publish
mise run test synvelis-project --test head_cas
mise run test synvelis-project
mise run test-project-real-fs
mise run test-rt
mise run check-headless-deps
```

ローカル検証は変更範囲の検証であり、merge 後の main SHA に対する統合検証とは区別する。headless Pass を、実 plugin ABI、Windows virtual-first 製品受入、3OS final acceptance、GUI/EXT-L3 の Pass と読み替えない。
