---
id: "EXP-Rcp05BranchRenderView01"
type: "impl"
status: "approved"
title: "RCP-05 BranchRenderView experiment record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
    - "docs/designs/rcp-05-branch-render-view.md"
---

# RCP-05 BranchRenderView experiment record

## 観測した判断

- 最新 main では branch render pin、canonical recipe、artifact lookup/store/GC が既に存在し、欠けていたのはそれらを一貫して読み取る read-only projection だった。したがって project production code や recipe identity を変更せず、render crate artifact lookup 境界への additive implementation に scope を狭めた。
- fork 直後の adopted/candidate は branch revision が両方とも初期 `BranchRevision(1)` になり得ることを実測した。authority の区別は revision 差ではなく branch id/payload digest（live-mirror absent vs captured payload present）で行う必要がある。
- scoped edit は target branch の scope digest/recipe keyだけを変え、sibling branchと live project/source state は不変だった。shared upstream clip edit は scope digestを変えず shared-context digest/recipe keyを両 branchで変えた。
- Undo は edited keyから元 keyへ戻り、Redo で edited keyへ戻った。Save/Reload 後も payload digest/context digest/recipe keyが同じ値へ再解決され、保存 derived state は不要だった。missing branch payloadは reload後も `RenderInputError::Corrupt` で fail-closed だった。
- `Active` reference が1つでも残る間は grace 0 sweep で artifactが保持され、片方を releaseしても他方の `Active` rootで保持された。`Pending` rootも reachability unknown として保持された。全 root release後に collect されるのは premature deletion ではなく契約どおりの lifecycle で、project raw source digestは変わらなかった。
- insufficient span は `FitRejection::InsufficientSpan`、quarantine は `LookupOutcome::Corrupt` として返り、どちらも Exact coverageへ昇格しなかった。

## 失敗・修正

- 初版 fixture は同じ sourceへ `Verified -> Verified` を再適用して `IllegalTransition` となった。共有 upstream edit用に独立した second source/clipを作り、状態遷移を一度だけ進める fixtureへ修正した。
- fork 直後 branch revision が同一であるという実測に合わせ、revision差を要求する誤ったoracleを authority pinの本質（branch/payload digest）へ修正した。
- lint で lifetime elision、`filter_map`、redundant bindingが指摘され、実装意味を変えずに修正した。

## 残件

現行 shared-context digest は scope外を保守的に fingerprint するため、semantic dependency closure に基づく unrelated branch precision は本 sliceで実現できない。これは identity contract の既存性質であり、本 sliceは dependent branch invalidation と branch-internal isolationのみを検証した。VCS late attach、remote share、runtime activation、GUI、実 plugin/実 OS/RT/PCM、artifact blob実renderは未実施/対象外。最終検証表は `evidence/sv294/` を参照する。
