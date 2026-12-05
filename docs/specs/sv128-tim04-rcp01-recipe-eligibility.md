---
id: "SPEC-Sv128Tim04Rcp01RecipeEligibility01"
type: "spec"
status: "approved"
title: "sv128 TIM-04 RCP-01 plugin-state Recipe/Eligibility typed seam"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# sv128 TIM-04 RCP-01 plugin-state Recipe/Eligibility typed seam

## What Should Be Built

Issue #128 の `TIM04-RCP-01` の headless slice として、`synvelis-project` が所有する plugin-state save/reload receipt と plugin 外部 asset の pin 状態を、offline render/export Recipe の Eligibility 判定へ渡す typed seam を提供する。seam は `crates/synvelis-project` 内で自己完結し、`synvelis-render` に依存しない。

seam が区別する入力は次のとおりである。

- plugin-state capture quality: `Coordinated`、`Quiescent`、`BestEffort`、`Unsupported`。
- blob を持たない typed capture failure: `CaptureFailed`、`Timeout`、`PermissionDenied`、`Crashed`、`Corrupt`、`Unavailable`、`Missing`。
- reload outcome: `Restored`、`Unsupported`、`NotCaptured`、`NeedsRebind`、`Failed`、`StoreFailed`、および reload receipt 不在。
- plugin 外部 asset の pin 状態: `Pinned`、`Unpinned`、`Live`、`Unresolvable`、`Unknown`。

文字列や bool へ縮退せず、quality、failure kind、reload outcome、asset pin 状態を型で表す。`Unknown` と `Unsupported` は exact-eligible と混同できない表現にする。

## Exactness requirement

exact evidence は、少なくとも次を同時に満たす場合だけ生成できる。

1. processor ごとの capture が `Captured` であり、quality が `Coordinated` または `Quiescent` である。
2. 同じ content-addressed manifest に対する reload receipt があり、その processor が `Restored` である。
3. 宣言された plugin 外部 asset がすべて `Pinned` であり、verified content digest を持つ。
4. save receipt の quality summary、processor coverage、manifest identity、reload receipt の対応関係、外部 asset reference に構造的矛盾がない。

`BestEffort` は blob digest が正しくても exact evidence に昇格しない。`Unsupported` と blob-less `Failed` から empty/zero/fake digest を作らない。reload receipt がない、reload が失敗した、asset が unknown/unpinned/live/unresolvable の場合も exact evidence を作らず、typed `Unknown` または `Unsupported` として残す。

## Fail-closed requirement

次は exactness の Unknown ではなく input error として扱い、空 evidence や部分的な exact evidence と混同しない。

- save receipt の quality summary が records と一致しない。
- save receipt が manifest name または manifest digest を欠く。
- save receipt が期待される live processor coverage を満たさない。
- save receipt または reload receipt で processor が重複する。
- save receipt と reload receipt の manifest name/digest が一致しない。
- reload receipt に save receiptへ存在しない processor がある。
- 同じ外部 asset reference が重複して供給される。

`Pinned` asset digest は呼び出し側が asset bytes と照合済みであることを表す。seam 自身は filesystem や plugin host を読まず、pin の検証そのものは行わない。未検証の asset を `Pinned` に捏造してはならない。

## Relationship to persisted projection

main 済みの `synvelis-render` persisted state projection（`docs/*/tim-04-rcp01-state-projection.md`、evidence `tim04-rcp01-projection.md`）は、store/manifest/blob integrity を検査し、`PluginStateProbe` 経由で render recipe resolution へ capture evidence を投影する。本 spec の seam はその重複ではなく、`synvelis-project` 側の save/reload receipt と外部 asset pin を一つの exactness handoff として判定する project-side contract である。manifest/blob を再読込みしない。

将来的な接続では、`synvelis-render` 側が persisted capture evidence を作り、production composition の non-RT control path が reload receipt と外部 asset pin evidence を集めて本 seam の assessment を構築する。dependency direction は render → project を維持し、project から render の probe 型を参照しない。downstream で exact に達しない state は、recipe resolution に新しい `UnknownCause` variant を追加するのではなく、既存の typed `PluginStateDegraded` / missing evidence の語彙へ写像する設計を維持する。

## Canonical compatibility

`PluginStateManifest` schema、`PLUGIN_STATE_SCHEMA_VERSION`、Project schema、canonical render recipe shape、recipe key layout、`CANONICALIZATION_VERSION`、HEAD/readback/Indeterminate Publish semantics、restore admission semantics は変更しない。本 seam の型は additive public API であり、既存の canonical recipe byte format に入らない。

## Out of scope / non-claims

- Issue #128 全体の close、Windows Virtual-first 製品受入、実 VST3/CLAP/AU、市販 plugin、物理機材、AudioLens cross-gate、3OS final acceptance を対象としない。
- 実 plugin ABI EXT-L3、crash/timeout/permission/blob corruption matrix の拡張、production composition wiring、offline render 実行、export、GUI/Native Editor は対象外である。
- `synvelis-render`、`synvelis-player`、`synvelis-app` の変更は行わない。
- RT callback/state-save path から filesystem IO を追加しない。
- 本 slice は `TIM04-RCP-01` row の完全な充足を主張しない。headless typed seam と negative oracle の範囲に限定する。

## Acceptance mapping

本 spec は Issue #128 の `TIM04-RCP-01` のうち、plugin-state save/reload quality receipt と外部 asset unknown を Recipe/Eligibility へ typed に渡し、`BestEffort` から無根拠な exact/BitExact eligibility を宣言しない部分を対象とする。save/restore 意味論や publish atomicity の変更、real ABI 受入、render/player/app 側接続は残件である。
