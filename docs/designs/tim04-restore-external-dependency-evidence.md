---
id: "DESIGN-Tim04RestoreExternalDependencyEvidence01"
type: "design"
status: "approved"
title: "TIM-04 restore external dependency evidence and admission design"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  implements:
    - "docs/specs/tim04-restore-external-dependency-evidence.md"
---

# TIM-04 restore external dependency evidence and admission design

## 責務境界

authoritative owner は `crates/synvelis-project/src/plugin_state.rs` である。external asset kind/reference/pin、processor ごとの dependency evidence、manifest persistence、Strict restore admission、Standard restore receipt への evidence 引き継ぎをここに置く。

`recipe_eligibility` は consumer であり、同じ語彙を re-export して assessment だけを行う。dependency truth を独自に作らない。`synvelis-player` は host capability adapter であり dependency discovery を行わない。`synvelis-render` は projection/resolution consumer であり、non-exact evidence を exact/BitExact へ昇格させない。依存方向 render → project は維持し、project は render probe 型を import しない。

## Evidence model

`PluginStateExternalDependencyEvidence` は processor ごとの capture evidenceである。

- `Unknown`: host/plugin が evidence を返さない。default であり、absence of evidence の唯一の意味である。
- `SelfContained`: state bytes が外部 mutable asset を必要としないという positive claim。
- `Referenced { assets }`: complete inventory という positive claim。各 asset は `PluginExternalAssetRef { processor, kind, locator }` と `PluginExternalAssetPin` を持つ。

`PluginExternalAssetPin` は `Pinned { digest }`、`Unpinned`、`Live`、`Unresolvable`、`Unknown` である。`Pinned` だけが verified bytes を意味する。`locator` は opaque identity であり、pin や content proof ではない。

exact eligibility は次のとおりである。

1. `SelfContained` は exact-eligible。
2. 非空 `Referenced` は全 asset が `Pinned` のときだけ exact-eligible。
3. 空 `Referenced` は exact-eligibleでない。依存がない事実は canonical に `SelfContained` で表すため、empty inventory を同義語として扱わない。
4. `Unknown`、pin `Unknown`、`Unpinned`、`Live`、`Unresolvable` は exact-eligibleでない。

non-exact reasonは `EvidenceUnknown`、`EmptyInventory`、`AssetPinUnknown`、`AssetUnpinned`、`AssetLive`、`AssetUnresolvable` として typed に保持する。成功、exact、self-contained と混同しない。

## Capture and persistence

`PluginStateCapture.external_dependencies` は port から session への入力である。capture 成功時だけその evidence を manifest record へ写す。unavailable/failed/unsupported capture には blob がなく、依存 inventory を発明できないため `Unknown` を記録する。

`PluginStateRecord.external_dependencies` と `PluginStateRestoreRecord.external_dependencies` は serde additive optional field である。schema version は v1 のままとし、field absence は `Unknown` にdeserializeする。`Unknown` の serialization は省略する。したがって evidence を持たない旧 v1 bytes は新 reader で読め、evidence を持たない新 writer output は旧表現と変わらない。

evidence を持つ新 v1 bytesを旧 reader が読むと、旧 reader の `deny_unknown_fields` により parse error になる。これは意図的な fail-closed compatibility boundary であり、unknown field を黙って捨てて exact と誤読する経路ではない。ordering key migration、project schema、canonical render recipe shape には拡大しない。

## Strict restore admission

`PluginStateSession::restore_with_policy(..., Strict)` は、plugin mutation 前に whole-manifest admission を実行する。既存の quality/coverage/duplicate/count/stable identity admission に加え、capture 済み record の `external_dependencies.non_exact_reason()` を検査する。1件でも non-exactであれば `PluginStateRestoreAdmissionFailure::ExternalDependency { processor_id, reason }` を集約し、blob integrity preflight の結果と併せて `PluginStateError::RestoreAdmissionRejected` を返す。

admission failure がある場合は verified blob bytesを plugin へ渡さない。これにより、複数 processor manifestで exact processor が先に mutation される partial restore を防ぐ。全対象が exact-eligible dependency evidenceを持ち、既存 admission と blob integrity も通る場合だけ restore executionへ進む。

## Standard restore receipt

`Standard` は既存の conditional per-record semanticsを変えない。blob integrity、identity admission、port outcomeは従来どおり record ごとに評価する。byte apply が成功すれば outcome は `Restored` だが、receipt record には manifest の dependency evidenceをそのまま複写する。これにより caller は `Restored`（bytesが届いた事実）と exactness evidenceを区別できる。`Restored` を exact/BitExact/self-contained の意味へ格上げしない。

## Recipe/Eligibility unification

external asset vocabularyの ownerは `plugin_state` である。`PluginExternalAssetPinEvidence` を canonical inventory entryとし、従来の `PluginExternalAssetPinInput` は type alias として残す。`recipe_eligibility` はこれらを re-exportするため、consumer の既存 import path を保ちつつ平行 enumを排除する。

`RecipeEligibilityInput` は独立した external asset vectorを受け取らない。save receipt record に persisted された dependency inventoryを authoritative input として使う。assessment は inventory を deterministic に外部 asset eligibilityへ写し、duplicate referenceや record owner mismatchを input error として fail-closedに返す。

exact plugin-state eligibilityには dependency evidenceも要求する。exact-eligible qualityと `Restored` reloadがあっても、dependency evidenceが non-exactなら `PluginStateRecipeUnknown::ExternalDependencyNotExact { reason }` に留める。pinned inventoryであっても、capture qualityや reloadが欠ければ exact にしない。

## Player and render consumers

現行 Ruviform host/plugin state hookは外部 dependency evidenceを返さない。したがって `synvelis-player` adapterは常に `PluginStateExternalDependencyEvidence::Unknown` を返す。state hookの成功や空情報を `SelfContained`/`Pinned` へ変換しない。Ruviform API拡張が必要な場合は Synvelis側で discoveryを重複実装せず別 slice とする。

`synvelis-render` の persisted projectionは、capture bytes/digest/bindingを検証した上で、non-exact dependency evidenceを `PluginStateProbeOutcome::CapturedWithNonExactDependencies` として表す。recipe resolverはこの variantを exact plugin-state evidenceへ入れず、既存の `PluginStateUnknown` causeに写像する。`UnknownCause` には新 variantを追加しない。

## Deferred concerns

- undo/history runtime re-apply、project-switch re-attach、restore orchestration。
- 実 plugin dependency discovery、Ruviform API拡張、real ABI evidence。
- dependency inventoryの canonical ordering を外部公開 schema として固定するかどうか。
- commercial plugin、GUI/UX/wire API、3OS/final acceptance。
