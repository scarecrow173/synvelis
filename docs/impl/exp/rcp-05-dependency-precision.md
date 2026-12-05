---
id: "EXP-Rcp05DependencyPrecision01"
type: "impl"
status: "approved"
title: "RCP-05 dependency precision experiment record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/designs/rcp-05-dependency-precision.md"
---

# RCP-05 dependency precision experiment record

## 観測した判断

- 初診では broad `shared_context_digest` が scope外全 objectを fingerprintし、unreferenced sourceのような render boundaryへ到達しない objectでも RecipeKeyを動かすことを確認した。
- 一度は branch pinを canonical key inputから完全に外す実装を試したが、lease外非退行 lane `rcp07_gate05_branch_edit_moves_key_adopt_pins_live` が、identical acousticsでも branch-pinned cache identityと live identityを区別する既存契約を持つことが分かった。この契約を lease外 testの緩和なしに保つため、pinを削除しない設計が必要だった。
- unrelated unreferenced media sourceの state editは、project-side broad shared digestを動かす一方、typed closureには入らず、render `RecipeKey`/`inputs_digest`/precision context/Exact artifact reuse/`classify_invalidation` を変えなかった。
- render closureに存在する strip fader `ParameterTarget` の base editは、key/context/inputs digestを動かし、publish済み旧 artifactを current Exactとして再利用しなかった。temporal extent unknownの classificationは full invalidationになった。
- fork直後 adopted/candidate、shared upstream edit、scoped edit isolation、Undo/Redo/Save/Reload、payload corruption、reference/GC lifecycle の既存 oracleは precision化後も非退行だった。
- `RecipeTarget.branch` の serialized pinを broad project pinのまま残し、canonical key inputでは両方の conservative digestを空集合 fingerprintへ射影すると、closure外 unrelated editで keyが保存され、closure内 scoped/shared editでは closure/`inputs_digest` 経由で keyが動いた。

## 失敗・修正

- 初版実装では `target.branch` を canonical bytesから除外したため、`rcp07_gate` の branch/live cache namespace oracleが失敗した。根本原因は「branch ownership modeの cache namespace契約」と「boundary-independent broad digestによる過剰失効」を同じ pin削除で扱ったことだった。
- 次に `RecipeBranchPin` 自体を closure partition digestへ再導出したが、`cb06_strip_render` が project pinと serialized recipe pinの一致を public contractとして検証しており、shared closureが broad shared setの部分集合である fixtureでは両立しなかった。これは testを緩めず precision化するには、serialized pinと canonical key inputを分離する必要があることを示した。
- 最終形では serialized `RecipeTarget.branch` を project pinどおりに残し、canonical bytesだけで broad scope/shared digestを射影する。これにより `cb06` pin equality、`rcp07` branch/live separation、closure-out false-positive rejectionを同時に満たした。
- canonical key derivation semanticsは broad pin digestから closure authorityへ変わるが、canonical byte encoding/layout/orderingは不変だった。`tim04` の version pinは encoding format drift guardなので、`CANONICALIZATION_VERSION` は 1 に戻した。pre-fix recordは migrationせず、fresh precision keyで broad-key recordを exactへ昇格させない。
- `BranchRenderContextIdentity` は broad pinではなく、projection境界で closureを scope/sharedに partitionした precision identityを返す。

## 残件

closure nodeの object granularityより細かい field-level precision、RCP-BR-03/04/06、runtime activation、VCS late attach、remote share、GUI、実 plugin/実 OS/RT/PCM、artifact blob実renderは未実施/対象外。最終検証表は `evidence/sv294/dependency-precision-verification.md` と `.jsonl` を参照する。
