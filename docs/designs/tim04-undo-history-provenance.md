---
id: "DESIGN-Sv128Tim04UndoHistoryProvenance01"
type: "design"
status: "approved"
title: "sv128 TIM-04 undo/history provenance metadata foundation 設計"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  depends-on:
    - "docs/designs/tim04-undo-history-plugin-state.md"
    - "docs/designs/tim04-save-path-wiring.md"
---

# sv128 TIM-04 undo/history provenance metadata foundation design

## 目的と適用範囲

本書は、approved design `docs/designs/tim04-undo-history-plugin-state.md` が後続 implementationへ要求した session/history metadata のうち、undo/history provenance foundationの型、owner、更新規則、canonical content digest、manifest correlationを確定する。runtime re-apply本体は設計しない。

対象は `ProjectController` の in-memory bookkeeping、`ProjectSession` の additive read surface、app production save pathからの annotationである。Project schemaや snapshot bytesへ provenanceを保存しない。

## 選択肢と採用案

### provenanceの置き場所

| 案 | 内容 | 評価 |
| --- | --- | --- |
| A | Project schemaへ履歴 metadataを追加する | snapshot bytesとVCS immutable bytesを変える。本 sliceの non-goalに反する。 |
| B | sessionだけが緩い metadata mapを持つ | controllerの undo/redo swapと分離し、contentと provenanceの対応が壊れやすい。 |
| C | controllerの undo/redo entryが `Project` と provenanceを一体に持つ | single writerが更新タイミングを所有でき、undo/redo swapで metadataが contentに追随する。 |

採用案は Cである。`history_states()` は従来どおり `Project` iteratorを返す adapterに留め、内部 entryだけを拡張する。provenance read APIは `ProjectController` と `ProjectSession` に追加するが、wire JSONへは出さない。

### content revisionの意味

undo後の live revisionを capture revisionへ偽装しないため、`content_revision` は undoイベントの revisionではなく、その contentがこの controller lineageで最初に live contentになった revisionとする。redo/undoで移動しても書き換えない。新しい editは新しい authoring eventなので、新しい live revisionを持つ。

この定義では、undoで戻った contentを saveし直した場合でも `content_revision` は original lineageを保持する。一方、manifest correlationは original revisionではなく、その contentについて後で得られた `SavedContentState.revision/head` を使う。したがって、revision 1の contentを undoで revision 3へ戻して saveし直した場合、provenanceは authoring revision 1と saved revision 3を別々に表せる。新しい captureがあれば saved revision 3へ相関し、undo event自体を capture revisionと偽らない。

### saved evidenceと migration

`SavedContentState` は exactに対応関係が分かる saved revision/headだけを表す。通常の `save` 成功では live revision/headを記録する。非 migration loadでは envelope revision/headを記録する。migrationを伴う loadでは、live projectが immutable snapshot bytesと同じ contentではないため、exact saved relationとして扱わず manifest correlationは `unknown` にする。既存 `controller.saved()` の互換 semanticsは変えない。

### manifest correlationの責務境界

| 案 | 内容 | 評価 |
| --- | --- | --- |
| A | appがscanして selected/ambiguousを決める | copy restoreの private selectionに近い policyをappへ複製する。 |
| B | project controllerがfilesystemを読む | controllerがbundle layoutとIO failureを所有し、in-memory single writerの境界を越える。 |
| C | appがread-only candidate collectionだけを行い、parse/correlation判定は project/controller moduleが行う | IO boundaryと判定境界を分けられる。判定はpure functionとして検証できる。 |

採用案は Cである。appは bundle配下の manifest objectを read-onlyに列挙・読込し、`is_manifest_name` で object名を検査して candidate name/bytesを集める。scan failureを潰さず `ManifestScanEvidence::Failed` にし、scanが directoryを作成することはない。`history_provenance` moduleが schema、project id、revision、head、content-derived nameを検査する。

## 型モデル

authoritative modelは `synvelis_project::controller::history_provenance` に置く。crate rootの `lib.rs`は変更しない。

- `HistoryContentProvenance`: `content_revision`、`saved_state`、`canonical_digest`、`manifest_correlation` を持つ。
- `SavedContentState`: exact saved content relationが分かる `revision/head`。
- `CanonicalContentDigestEvidence`: `Digest(ContentDigest)` または typedな `Unavailable`。
- `ManifestCorrelation`: `Unsaved` / `NotCaptured` / `Selected` / `Ambiguous` / `Unknown`。
- `PluginStateSaveEvidence`: app receiptを controllerへ渡すための最小 outcome。`Published`、capture未実行、quality rejected、capture/publish failureを区別する。
- `ManifestScanEvidence`: complete scan、candidate read/scan failure、scan不在を区別する。manifest bytesの parseには slice1の canonical parserを使う。
- `PluginStateProvenanceAnnotation`: save revision/head、save outcome、scan evidenceを束ねる。

app receiptの `Published` は correlation入力であって、全 history entryを selectedにする根拠ではない。annotationは live provenanceが同じ revision/headを持つ場合だけ適用する。stale targetは errorではなく typedな未適用結果とする。production save pathは synchronousなので通常は一致し、不一致は黙って成功へ昇格しない。

## Canonical content digest算法

`render_input::canonical_fingerprint` は display-name-freeな render recipe scopeの digestであり、whole-project history provenanceの意味とは異なるため流用しない。本 sliceの digestは exact project contentの監査 evidenceであり、display nameも contentとして含める。project equalityや save successの証拠へ格上げはしない。

算法は次のとおりである。

1. `Project` をcloneし、`id_watermark` を0へ固定する。watermarkはID予約の派生状態であり、同じ authoring contentを watermark差だけで別 contentにしない。
2. 非 finite floatを拒否する compact JSON serializerで serializeする。serde_json既定の非 finite floatの扱いに依存しない。
3. いったん JSON Valueへparseし、object keyを再帰的に lexicographic orderへsortする。array orderは意味を持つので保持する。
4. canonical Valueを同じ finite serializerで compact bytesへserializeする。
5. そのbytesの SHA-256を `ContentDigest` とする。

この算法では struct field順、serde_jsonの `preserve_order` feature、map implementationに依存しない。`render_policy` は persisted authoritative inputなので opaque JSONのまま contentへ含める。`smf_documents` など persisted provenanceも project contentとして含める。session/runtime stateは `Project` に存在しないため除外するという扱いは発生しない。

digestが作れない場合は空 digestや serialize済み一部分で誤魔化さず、`Unavailable` にする。理由は非 finite float、serialization failure、canonicalization failureを区別する。digest mismatchを自動的に ambiguousへは倒さない。digestは補助 evidenceであり、manifest correlationは revision/head/project idと manifest validityで判定する。digestが unavailableなら監査 evidenceが弱いことだけを表す。

## Correlation判定

schema v1の判定順は次のとおりである。

1. saved evidenceがなく、positiveに unsavedと分かる contentは `Unsaved`。
2. すべての save outcomeで scan evidenceを要求する。capture未実行や quality rejectは「今回の save が新しい manifestを publishしなかった」ことの evidenceであって、同一 revision/headの既存 manifest不存在の証明ではない。scan不在は `Unknown(ScanMissing)`、scan/read failureは `Unknown(ScanFailed)`。
3. valid matching candidateが0件のときだけ、save outcomeに応じて `NotCaptured(CaptureNotAttempted)` / `NotCaptured(QualityRejected)` / `NotCaptured(CaptureOrPublishFailed)` を返す。published receiptで0件なら receiptとscanの矛盾なので `Unknown(PublishEvidenceInconsistent)`。
4. candidate nameが bytesの content-derived nameと一致しない場合は `Unknown(CandidateUnreadable)`。この bytesは corruptであり、candidateでないと証明できない。
5. JSON parse failureは `Unknown(CandidateUnreadable)`、supported schema以外は `Unknown(CandidateUnsupportedSchema)`。
6. project idまたはrevisionが違う valid candidateは対象外。project/revisionが一致しても `project_head` がない場合は `Unknown(CandidateMetadataUnknown)`、headが違う場合は対象外。
7. いずれかの suspect candidateが unknownなら、selected/ambiguousへ進まず `unknown` にする。corruptなもう一件が実は一致 candidateである可能性を排除できないからである。
8. valid matching candidateが1件で、negative outcomeと矛盾しないなら `Selected` とし、manifest name/digestを保持する。capture未実行や quality rejectは既存 manifestの存在と矛盾しない。published receiptの name/digestが欠けているか scan結果と違う場合は `Unknown(PublishEvidenceInconsistent)`。capture/publish failure receiptは publish完了を証明できないため、matching objectが readbackできてもその事実だけでは `Selected` へ昇格せず `Unknown(PublishEvidenceInconsistent)` とする。
9. valid matching candidateが2件以上なら `Ambiguous(MultipleMatchingManifests)`。timestamp、file name、digest、enumeration orderで選択しない。slice1 ordering migration merge後の ordered candidateにも ordering key自体はあるが、undo/history provenanceは copy restoreの latest-selection surfaceではなく、同一 content revision/headへ相関する manifestが一意な場合だけを `Selected` とする。したがって複数一致を ordering keyで `Selected` へ昇格しない。

slice1 ordering migrationは `22699b62` として先にmergeされた。本 sliceは canonical parser `parse_plugin_state_manifest` を使い、missing fieldを legacy unordered、explicit null/zero/非 integerを malformedとして fail-closedに扱う ordering key contractを消費する。ordering keyはあくまで同一 revision/head内の順序 evidenceであり、capture quality、exactness、runtime restoration、unique content correlationへ昇格しない。copy restoreの authoritative selection semanticsは変更しない。

## 更新規則

controllerは live content用の provenanceを一つ持ち、undo/redo stackの各 entryが `Project` と provenanceを保持する。

- `ProjectController::new`: revision 0、`Unsaved`。
- `new_at_revision`: asserted revision、`Unknown(CorrelationEvidenceMissing)`。savedと偽らない。
- `apply`: mutation成功後、前 live entryを undo stackへ移し、新 revisionを `Unsaved` とする。redoをclearする。
- `undo` / `redo`: projectと provenanceを一体にswapし、live revisionだけを進める。空 stackは `Ok(false)`。
- `save`: saved revision/headを記録し、manifest correlationは `Unknown(CorrelationEvidenceMissing)` にする。capture成功を仮定しない。
- `load`: stackをclearする。非 migrationなら saved revision/headを持つ `Unknown`、migrationなら exact saved relationを持たない `Unknown` とする。

`ProjectSession` は `live_content_provenance` と `history_content_provenance` を read-onlyで返す。undo/redoの戻り値は `Result<bool, Error>`のままであり、engine/control notificationの回数と意味を変えない。provenanceには runtime restorationを示す fieldを作らない。

## App save annotation

appの production save orderingは変えない。project snapshot、ledger sidecar、plugin dock sidecar、VCS-facing `main.json` が landedしたあとに、既存どおり plugin-state capture/publishを行う。

capture後、appは次を行う。

1. `PluginStateSaveReport` を `PluginStateSaveEvidence` へ写像する。`NotCaptured`/`QualityRejected` は今回の capture/publish outcomeの positive evidenceだが、既存 manifest不存在の証明へ格上げしない。
2. すべての save outcomeで bundle配下の plugin-state manifest objectを read-onlyにscanする。scan/read failureは握りつぶさず `ManifestScanEvidence::Failed` とし、scanは directoryを作成しない。
3. revision/head/outcome/scanを controller annotationへ渡す。
4. annotation結果を project save receiptや `project_info` JSONへ混ぜない。project save成功、plugin-state capture/publish、manifest correlation、runtime restorationを別 factに保つ。

scanは RT callbackやstate-save pathから行わない。control planeの save pathだけで行う。scanのために appが selection policyを複製することはない。

## 非回帰と残件

`history_states()` の item type、undo oldest-first→redo順、controller_storeの atomicity/save/reload oracle、plugin_state、VCS correlation、project-switch reattach、ui_opsを変えない。crate-root re-export、docs index、wire/API、GUI、runtime restore execution、VCS/copy runtime continuityは後続または Coordinator 統合課題に残す。
