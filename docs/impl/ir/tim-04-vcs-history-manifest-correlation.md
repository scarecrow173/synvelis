---
id: "IMPLIR-Tim04VcsHistoryManifestCorrelation01"
type: "impl-ir"
status: "implemented"
title: "TIM-04 VCS history manifest correlation implementation record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 VCS history manifest correlation implementation record

## Implemented boundary

実装は `synvelis-project` の headless resolver/copy restore pathに閉じる。production composition-root wiring、Undo/History UI、destination plugin rebind/restore execution、real ABI、GUI/EXT-L3、creative branch/Adopt/GC semanticsは実装していない。

## Resolver metadata

`ReadOnlyProjectProjection` に optional な `source_revision`を追加した。public struct literal compatibilityを保つため、既存 `new` は metadataなしを意味し、resolverだけが `with_source_revision`を使う。`parse_project_untyped` は source bytesの `SnapshotEnvelope.revision`を返し、Live/Saved/Recovery/VCSの resolver pathが同じ仕組みで metadataを保持する。

VCS copyでは `fixed_revision`、index generation、repository id、project path、capture generationを project revisionに使わない。copy project envelope revisionと snapshot file nameは `source_revision`から導く。metadataを持たない手組み snapshotは fail-closedである。

## Authoritative selection

copy restoreの candidate validationと correlationは `restore/mod.rs` の単一 helperに置く。VCS correlation keyは owning `project_id`と source envelope revisionである。VCS bytesは saved HEAD名を持たないため、manifest `project_head`は照合しない。headを持つ manifestと持たない manifestのどちらも candidateに含め、同一 project/revisionに複数一致すれば ambiguous failureにする。

`Saved` locatorの project_head照合と mismatch failureは変更していない。schema v1 orderingは導入せず、複数一致を推測で解かない。

## Failure policy

candidate 0件、no-match、ambiguous、invalid manifest name、content-derived name mismatch、corrupt JSON、unsupported schema versionは成功にしない。foreign project candidateは successful correlationの根拠にしない。referenced blob missing/digest mismatchは publish前に失敗する。copyされる manifest bytesと blob bytesは verbatimであり、destination用に project identity/revision/headを書き換えない。source mutable HEADは変更しない。

## Intentional behavior change

`vcs06_restore_matrix` にあった「VCS locatorは stable revision/head metadataを持たないので unsupported」pinは、この sliceの intentional behavior changeで更新した。新しい基準では unsupportedなのは resolver source revision metadataを持たない VCS snapshotであり、正規 resolver経由の VcsStaged/VcsCommitted snapshotではない。VCS固有の positive/negative oracleは `tim04_vcs_history_manifest_correlation.rs` に置く。

## Tests

追加・更新した oracleは次を観測する。

- committed positive copyと staged positive copyが source HEAD進行後も historical manifest/blobを verbatim copyする。
- VCS locator文字列や index generationを project revisionに混同しない。
- migrated schema v12 snapshotが source bytes revisionで positive correlationする。
- unsupported legacy schemaが resolverで fail-closedになる。
- no-match、ambiguous、foreign only、corrupt/invalid manifest、missing blob、blob digest mismatch、metadata不在で destination publishされない。
- Saved project_head mismatchと existing Live/Saved/Recovery copy restore semanticsが非回帰である。
- plugin instance identity/stable ID preservationが VCS historical copyでも保たれる。

## Explicit limitation

schema v1には同一 project/revision内の orderingがない。したがって複数一致は順序を推測せず ambiguityとして失敗する。schema ordering migration、production Undo/History policy exposure、destination-side rebind execution、real ABI/offline render、GUI、最終製品受入は後続 laneの残件である。
