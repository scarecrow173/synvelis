---
id: "SPEC-036Rt05AqWvBn7yKp2sXdLm"
type: "spec"
status: "approved"
lifecycle: "current"
title: "RCP-05 BranchRenderView — read-only headless projection"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/294"
---

# RCP-05 BranchRenderView — read-only headless projection

## Context

RCP-01..02 は canonical recipe key、artifact manifest/store/lookup/GC、branch pin plumbing を提供する。一方、branch authority（project/variant/branch/revision/payload digest）から boundary、fresh recipe resolution、artifact lookup/reference state、validity、coverage までを一貫して読み取る typed projection は存在しなかった。本 spec は synvelis#294 の最初の headless slice として、その read-only projection の契約を定義する。Adopt runtime activation、VCS late attach workflow、remote share、GUI、実 plugin/実 OS/RT/PCM acceptance は対象外である。

## Requirements

### R1: read-only projection

projection は `Project`、`BranchContentStore`、`ArtifactStore`、render job、runtime plan、VCS を一切変更しない。attach/release/pend/publish/sweep は test fixture または caller が projection の外で明示的に行う。projection 自体が GC root を作成・更新・解放してはならない。

### R2: authority pin と acoustic identity の分離

projection は少なくとも project id、caller が観測した live revision、variant set id、branch id、branch revision、captured payload digest（live-mirror では absent）を authority provenance として返す。これらは render 参照の解決元を示す pin であり、hashed recipe identity に追加しない。hash 側の acoustic identity は canonical scope digest と shared-context digest だけであり、既存 `RecipeBranchPin` 契約を変えない。

### R3: boundary と recipe reference

boundary、temporal domain、renderer profile、output contract、外部 evidence port は caller supplied とし、projection は boundary や compatibility profile を推測・捏造しない。recipe reference は fresh `RecipeResolution` を保持し、`RecipeKey`、canonical recipe、provenance を typed に区別する。`Unknown` と `Unsupported` は valid/resolved と混同せず、recipe key が存在しないため lookup を行わない。

### R4: artifact reference と validity

artifact side は recipe index candidate、authoritative `CacheLookupResult`/`LookupOutcome`、candidate fitness rejection、各 candidate の `ReferenceRecord` を返す。`ArtifactReference` は GC root であって validity の証明ではない。`Active`・`Pending`・`Released` を表示・判定上同一視せず、`Pending` は reachability unknown（GC では保持側）として残す。validity は Exact/Preview/Stale/Unverified/Corrupt/Missing/Denied/Unknown/Unsupported の authoritative vocabulary を再分類で曖昧にしない。

### R5: coverage

coverage は artifact が存在することとは別に、requested span、required ports、compatibility profile、intended use に対して判断する。Exact coverage、Preview coverage、NotCovered を typed に区別し、insufficient span、port contract mismatch、incompatible profile 等の rejection evidence を落とさない。coverage を「index entry がある」「reference がある」「blob がある」だけで合格にしない。

### R6: invalidation と再解決

fork 直後、同一 acoustic content の adopted/candidate は同一 recipe key と同じ verified artifact reference を再解決できる。branch 内部 edit は target branch の scope identity/recipe key だけを変え、sibling branch、live source/PCM/project state を変えない。shared upstream edit は依存する branch の shared-context identity/recipe key を変える。Undo/Redo/Save/Reload 後は保存された derived state に頼らず、同じ authority state から同じ recipe/artifact/validity/coverage を再解決する。古い artifact は revision が一致するという理由だけで current valid へ昇格しない。

現行 main の shared-context digest は scope 外の保守的 fingerprint であり、semantic dependency closure より広く invalidation する。したがって unrelated branch precision（変わらないべき branch を変えない最小化）は本 slice の完了条件ではなく、既存 identity 契約の保守的性質として正直に記録する。

### R7: fail-closed

corrupt/missing branch payload、unresolved recipe、corrupt/quarantined artifact、missing blob、insufficient span、port mismatch、unknown coverage、unsupported manifest を valid/exact に昇格しない。空の evidence や index miss を成功と読み替えない。

## Out of scope

- Adopt runtime activation/publish、RT plan、runtime activation failure handling。
- VCS provider write/stage/commit/push、commit 後 late artifact attach workflow、remote share receiver reevaluation。
- GUI/GPUI、実 plugin、実 OS、RT timing、実 PCM equivalence、consumer acceptance。
- Semantic Merge/Cherry-pick/Blend、artifact blob の実 render。
- Project/Branch への recipe key、artifact id、runtime NodeId、plan id、coverage verdict の永続化。
