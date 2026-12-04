---
id: "DESIGN-Tim04VcsHistoryManifestCorrelation01"
type: "design"
status: "approved"
title: "TIM-04 VCS history manifest correlation design"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 VCS history manifest correlation design

## 責務境界

correlation と candidate selection の authoritative implementation は `synvelis-project/src/restore/mod.rs` の selection helper に置く。test や caller 側で同じ revision/head 判定を複製しない。`PluginStateStore` と `RestorePluginStateSource` は immutable manifest object の persistence/enumeration/read を担い、selection 判定を持たない。既存 chain が導入した additive seam を再利用し、重複実装しない。

## Resolver metadata design

`SnapshotIdentity` と `ImmutableSnapshot` は public struct であり、test fixture が struct literal で構築している。required field を追加すると lease 外の既存 fixture を壊す。そこで本 slice は private fields を持つ `ReadOnlyProjectProjection` に optional な `source_revision` を保持する。resolver は `ReadOnlyProjectProjection::with_source_revision` を使い、source bytes の `SnapshotEnvelope.revision` を migration 後 projection と一緒に保持する。互換 constructor `new` は metadata なしを表し、VCS copy に供給された場合は fail-closed になる。

この配置は projection semantics を広げるものではなく、public struct shape を変えずに resolver metadata を immutable snapshot と同じ lifetime で運ぶための境界である。`source_revision` は VCS commit id、index generation、repository id、project path、capture generation と混同しない。

`parse_project_untyped` は envelope revision も返す。Live/Saved/Recovery/VCS のすべての resolver pathが同じ metadata を保持するが、既存 Live/Saved/Recovery correlation は locator 由来の従来 semantics を維持する。VCS copy envelope の revision と snapshot file name だけは、この immutable metadata から導く。

## project_head semantics

VCS bytes から saved HEAD 名は導けない。設計は head-insensitive matching とする。manifest `project_head` の有無や値は VCS selection から外し、owning `project_id` と source envelope revision が一致する candidate をすべて数える。1件だけなら選択し、2件以上なら ordering を推測せず ambiguous failure にする。

この設計は `project_head` を持たない manifest を排除しない。同時に、head を持つ manifestを優先もしない。`Saved` locator における project_head mismatch の fail-closed semantics は変更しない。

## Selection algorithm

1. snapshot locator から correlation key を導く。`VcsStaged` / `VcsCommitted` は projection に保持された immutable source envelope revision を使う。metadata がなければ typed failure にする。
2. source port の candidate をすべて読む。name format、content-derived name、JSON parse、schema version を検証し、1件でも不正なら失敗にする。
3. owning `project_id` が違う candidateを外し、残りを project revisionで照合する。VCSでは project_headを照合しない。
4. 一致が1件ならその `(name, bytes, parsed manifest)` を返す。0件なら no-match、2件以上なら ambiguous とする。

preflight と materialize は同じ helperを使う。manifest bytesは verbatim で destination `DirectoryPluginStateStore` へ publishし、referenced blob は digest検証後に copyする。source storeの mutable HEAD は read-onlyであり、進めたり巻き戻したりしない。

## migrated / legacy snapshot

supported legacy schema は resolver が ordered migration ladderで current projectionへ移す。correlation に使う revisionは migration後の再計算値ではなく、source bytesの envelope revisionである。v12 routing fixtureのように processorを含む supported snapshotは positive copyを許可する。unsupported legacy schemaは resolverが `UnsupportedSchema` で失敗し、manifest selectionに到達しない。この意味論は schema ordering migrationを必要としない。

## Failure surface

selection 固有の失敗は `RestoreError::PluginStateSelection` を維持する。VCS copy envelope revision metadata不在は plugin processorの有無に関係なく copy revisionを決められないため `RestoreError::InvalidRequest`、plugin-state correlationで検出される場合は `PluginStateSelection` とする。blob transport failureは `Io`、blob digest mismatchは `Validation` であり、いずれも publish前に失敗する。

## 設計上の残件

schema v1には同一 revision 内 orderingがないため、複数一致は制限付きの fail-closedである。ordering migrationが必要かどうかは本 sliceでは判断しない。production Undo/History UI、composition-root policy exposure、destination plugin rebind/restore execution、real ABI/offline render、GUIは後続である。
