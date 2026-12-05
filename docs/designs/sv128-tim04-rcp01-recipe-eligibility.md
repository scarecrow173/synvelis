---
id: "DESIGN-Sv128Tim04Rcp01RecipeEligibility01"
type: "design"
status: "approved"
title: "sv128 TIM-04 RCP-01 plugin-state Recipe/Eligibility typed seam design"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  implements:
    - "docs/specs/sv128-tim04-rcp01-recipe-eligibility.md"
---

# sv128 TIM-04 RCP-01 plugin-state Recipe/Eligibility typed seam design

## 責務境界

`crates/synvelis-project/src/recipe_eligibility.rs` は、TIM-04 の保存品質 evidence を Recipe/Eligibility へ渡すための authoritative な exactness 判定を所有する。対象入力は `PluginStateReceipt`、`PluginStateRestoreReceipt`、外部 asset pin input である。store、manifest、blob、plugin host、render recipe、artifact cache は直接読まない。

この配置により、exactness 判定を test、caller、document に複製しない。`synvelis-project` は `synvelis-render` に依存せず、既存の依存方向 render → project を保つ。将来 render 側から接続する場合も、project 側は owned receipt/evidence を受け取るだけであり、render の `PluginStateProbe` や `ExternalAssetProbe` を project 側へ import しない。

## Data shape

seam の public type は次の 4 群に分かれる。

1. 入力: `RecipeEligibilityInput` と `PluginExternalAssetPinInput`。
2. 構造検査 error: `RecipeEligibilityInputError`。
3. typed assessment: `PluginStateRecipeEligibility`、`ExternalAssetRecipeEligibility`、その `Unknown`/`Unsupported` cause。
4. exact handoff: `RecipeExactEvidence`、`PluginStateExactEvidence`、`ExternalAssetExactEvidence`。

`PluginStateRecipeEligibility` は processor ごとに `Exact`、`Unknown`、`Unsupported` の三態を持つ。`Unknown` は少なくとも `CaptureNotExact`、`CaptureFailed`、`ReloadMissing`、`ReloadNotCaptured`、`ReloadNeedsRebind`、`ReloadFailed`、`ReloadStoreFailed` を区別する。`Unsupported` は capture/reload のどちらが unsupported かを区別する。

`ExternalAssetRecipeEligibility` も `Exact`、`Unknown`、`Unsupported` の三態である。asset identity は processor、kind、locator を持つ `PluginExternalAssetRef` で表し、pin 状態は `Pinned { digest }`、`Unpinned`、`Live`、`Unresolvable`、`Unknown` で表す。locator は opaque identity であり、content identity ではない。exactness は verified digest を持つ `Pinned` に限る。

## Exactness authority

`assess_recipe_eligibility` はまず receipt input の構造整合性を検査し、その後で record ごとの eligibility を分類する。`RecipeEligibilityAssessment::exact_evidence` は assessment 内のすべての processor と asset が `Exact` の場合だけ `RecipeExactEvidence` を返す。一つでも `Unknown`/`Unsupported` があれば typed blocker vector を返し、部分的な exact evidence を成功として返さない。

blob-less outcome は digest を持たない。`Unsupported` と `Failed` は `PluginStateOutcome` の構造上 digest field を持たないため、seam は empty/zero/fake digest を合成する経路を持たない。`BestEffort` の `CaptureNotExact` は実 blob digest を evidence identity として保持するが、その digest は exact eligibility の根拠ではない。

## Save/reload receipt coupling

save receipt と reload receipt は manifest name と manifest digest が一致する場合だけ結合する。manifest identity を欠く save receipt、name/digest mismatch、coverage mismatch、duplicate processor、save に存在しない reload record は `RecipeEligibilityInputError` である。これは persistence や caller wiring の構造的不整合であり、plugin が exact-eligible でないこととは別の故障域である。

reload receipt 不在は input error ではない。save/reload quality receipt の一部が欠けていることを表す typed `ReloadMissing` とする。この区別により、caller が reload evidence を集め忘れた場合に capture quality だけを見て exact と誤判定する経路を防ぐ。

`Restored` 以外の reload outcome は exact evidenceにしない。`Unsupported` は capability 不在、`NotCaptured`/`NeedsRebind`/typed failure/store failure は unknown である。stable identity admission の意味論そのものは `plugin_state` に残し、seam はその outcome を再解釈しない。

## External asset pin boundary

`Pinned { digest }` は、asset bytes が呼び出し側で digest 検証済みであることを意味する。seam は filesystem/network/live input を読まないため、pin 検証の責務は production composition または render-side adapter に残る。`Unpinned`、`Unresolvable`、`Unknown` は typed unknown、`Live` は unsupported である。unknown を成功に読み替えず、pin 不能な live asset を unpinned と混同しない。

external asset input は重複 reference を error にする。`RecipeEligibilityAssessment` では reference で sort し、caller が順序依存の canonical bytes を新設しなくても deterministic に観測できるようにする。ただしこの assessment serialization は canonical recipe shape ではなく、RCP-01 の recipe key layout とは独立である。

## Existing projection との分担

main 済みの `synvelis-render` persisted projection は store HEAD/manifest/blob integrity を検査し、capture outcome を recipe resolution へ投影する。本 seam はその投影を再実装しない。project-side seam は、保存済み capture だけでなく reload receipt と外部 asset pin を含む exactness handoff を表す。

render 側接続では、projection が persisted capture outcome を供給し、production composition の non-RT control path が reload receipt と asset pin evidence を構築し、両方を本 seam の input へ変換する。exact に達しない plugin state は既存の typed `PluginStateDegraded` / missing evidence handling へ写像し、recipe の `UnknownCause` に新しい variant は追加しない。lease 上その接続は実装しない。必要な adapter は render/player/app 側の責務であり、本 slice の design non-goal である。

## Compatibility and RT boundary

既存の `PluginStateStore`、`PluginStateManifest` schema、Project schema、HEAD/readback/Indeterminate Publish reconcile、publish atomicity、restore admission、canonical render recipe shape、recipe key layout、`CANONICALIZATION_VERSION` は変更しない。変更は additive public API と、テスト/assessment で aggregate consistency を検査するための `PluginStateQualitySummary::of` の public 化だけである。

seam は pure data transformation であり、filesystem IO、process spawn、plugin invocation、RT hook を持たない。RT callback/state-save path に新しい filesystem IO は追加しない。

## Deferred concerns

- render/player/app 側で receipt と external asset pin evidence を収集し、本 seam を production composition へ接続する。
- 実 plugin ABI EXT-L3、offline render/export 実行、Windows virtual-first 製品受入、crash/timeout/permission/blob corruption matrix 拡張。
- Undo/History/Copy Restore における品質維持の残検証。
- 外部 asset pin を実際に解決・検証する adapter とその schema/version 契約。
