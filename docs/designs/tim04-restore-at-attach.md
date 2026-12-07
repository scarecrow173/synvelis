---
id: "DESIGN-Sv128Tim04RestoreAtAttach01"
type: "design"
status: "approved"
title: "sv128 TIM-04 restore-at-attach design"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  implements:
    - "docs/specs/tim04-restore-at-attach.md"
---

# sv128 TIM-04 restore-at-attach design

## 責務境界

manifest selection と restore admission の authoritative ruleは `crates/synvelis-project/src/plugin_state.rs` に置く。app/composition側は candidate collection、production policy選択、coverage/endpoint/generationの実行可否判定、endpoint lifecycle execution、receipt統合だけを行い、correlation policyを複製しない。restore orchestrationは `crates/synvelis-app/src/composition.rs` の `restore_plugin_state_at_attach` 1箇所に置き、record集計の authoritative ruleは同じファイル内の execution finalizer 1箇所に置く。testやdocsへ同じ変換表を複製しない。

`PluginStateRestoreOutcome` は project crateの public typed outcomeであり、missing blob、corrupt blob、store read failure、stable identity admission rejectionを区別する入力である。compositionはこの入力を top-level receiptへ写すときに一律 `StoreFailed` や `PartialRestore` へ潰さない。project crateの admission/store semanticsは変更しない。

## 1. failure taxonomyとmapping

top-level `failure_reason` の写像は次のとおりである。ここでいう exact causeは、少なくとも1件の recordを実行不能または degradedにした原因のうち、per-record receiptが保持する typed causeを指す。

| 入力 / 実行状態 | top-level reason | verdict / execution |
| --- | --- | --- |
| 新規 unsaved project | `new_project_no_saved_state` | `no_op` / `not_applicable` |
| project processorなし | `no_project_processors` | `no_op` / `not_applicable` |
| saved-state targetなし | `no_saved_state_target` | `skipped` / `not_applicable` |
| manifest candidateなし | `no_candidates` | `skipped` / `not_applicable` |
| correlated manifestなし | `no_correlated_manifest` | `skipped` / `not_attempted` |
| candidate validation、ambiguity、duplicate ordering、total ordering不在 | `selection_invalid` | `failed` / `not_attempted` |
| manifest parse/schema failure | `manifest_invalid` | `failed` / `not_attempted` |
| manifest/store scan、manifest read、planningのstore failure | `store_failed` | `failed` / `not_attempted` |
| registryにplugin artifact routeなし | `artifact_unavailable` | `unavailable` / `not_attempted` |
| capture composition、active endpoint binding、endpoint setなし | `endpoint_unavailable` | `unavailable` / `not_attempted` |
| `NeedsRebind`、missing stable identity、binding identity mismatch、project binding unresolved | `binding_unavailable` | 全件なら `failed` または `unavailable`、一部適用なら `degraded` |
| blob missing (`PluginStateRestoreOutcome::Failed{kind:missing}`) | `blob_missing` | 全件なら `failed`、一部適用なら `degraded` |
| blob corrupt (`Failed{kind:corrupt}`) | `blob_corrupt` | 全件なら `failed`、一部適用なら `degraded` |
| blob/store read failure (`StoreFailed{operation,kind}`) | `store_failed` | 全件なら `failed`、一部適用なら `degraded` |
| endpoint absent、coverage gap、control generation mismatch | `endpoint_unavailable` | 全件なら `unavailable`、一部適用なら `degraded` |
| lifecycle stop/deactivate/restore/drain/re-enumerate/activate/start failure | `lifecycle_failed` | 全件なら `failed`、一部適用なら `degraded` |
| parameter enumerationが current以外 | `parameter_enumeration_degraded` | `degraded` |
| capture qualityが exact-eligible未満 | `capture_quality_degraded` | `degraded` |
| 一部だけ apply、または複数の異種 causeが混在 | `partial_restore` | `degraded` / `partial` |

`blob_missing` と `blob_corrupt` は additive taxonomyである。`store_failed` は store操作失敗だけに使い、blob不存在や内容破損をここへ混ぜない。`binding_unavailable` は endpoint/store failure語彙へ潰さない。

## 2. mixed cause rule

receiptには additiveな `failure_causes` を持たせる。各行は processor単位の実測 causeであり、少なくとも次を区別する。

- `pre_execution`: project側の `PluginStateRestoreOutcome` をそのまま保持する。`NeedsRebind` の reason、`StoreFailed` の operation/kind、blob missing/corruptを失わない。
- `endpoint_rejected`: endpoint absentとcontrol generation mismatchを区別する。coverage由来の stable identity/binding不整合は project-side `NeedsRebind` outcomeまたはcoverage countで表し、endpoint rejection語彙へ混ぜない。
- `lifecycle_failed`: 停止した lifecycle stageを保持する。
- `parameter_enumeration_degraded`: invalidated/unsupported/unknown/failedを保持する。
- `capture_quality_degraded`: manifestに記録された achieved qualityを保持する。
- `missing_live_state`: live project processorが manifestへない coverage gapを保持する。

単一 kindの pre-execution causeだけがある場合は、top-level `failure_reason` をその exact causeへ写す。複数 kindが混在する場合の top-levelは deterministic priority `store_failed` → `binding_unavailable` → `blob_corrupt` → `blob_missing` → `endpoint_unavailable` とする。ただし一部 recordが apply済みで overallが partial continuityなら、従来どおり top-levelは `partial_restore` とし、exact causeは `failure_causes` で開示する。per-record receiptを消さないので、top-levelが priorityまたは partialを示しても exact causeは失われない。

`Unsupported`/`NotCaptured` だけで apply対象がない場合は integrity failureではなく `no_restorable_records` とする。mixed Unsupported + appliedは既存契約どおり `degraded/partial_restore` に留める。

## 3. endpoint unavailable rule

endpoint適用不能は次の順で fail-closedに判定する。

1. `artifact_unavailable`: registry rebuildが空で、project processorへ供給する artifact routeがない。
2. composition/pairingなし、active endpoint bindingなし、endpoint set empty: overall `endpoint_unavailable`。
3. project processorが endpoint listへない、または `ProjectProcessorWithoutEndpoint` coverage gapがある: record-level `endpoint_unavailable`。
4. stable identityがない、project bindingが unresolved、stable identityと routing bindingが不一致: record-level `binding_unavailable` 系。endpoint/store failure語彙へ写さない。
5. 選択 generationと control surface generationが不一致: record-level `endpoint_unavailable`。

endpoint unavailableだけなら overall `unavailable` とする。1件でも別recordが apply済みなら overall `degraded` / `partial` に留め、`restored` へ昇格しない。coverage gapは manifest coverage (`missing_states`) とは別に記録する。

## 4. stale generation rule

fresh attachで選択した generationと control surface generationが一致しない場合、bytesを restore hookへ渡さない。判定は lifecycle mutation前の `execute_restore_record` で行い、record-level outcomeを `endpoint_unavailable`、停止 stageを `not_attempted`、rollbackを `not_needed` とする。generation一致の control caseでは lifecycleが実行されるため、oracleは両方を比較して vacuousでないことを示す。stale generationは RT active状態の診断ではなく、publish/control generation不一致への fail-closed防御である。

## 5. parameter enumeration rule

post-restore re-enumerationは control dispatch authoritative pathを通る。status mappingは次のとおりである。

| status / error | activation継続 | receipt |
| --- | --- | --- |
| `Current` | 継続する | 単独では degradedにしない |
| `Invalidated` | 継続する | byte application後でも `parameter_enumeration_degraded` |
| `Unsupported` | 継続する | byte application後でも `parameter_enumeration_degraded` |
| `Unknown` | 継続する | byte application後でも `parameter_enumeration_degraded` |
| scan error / dispatchなし / `Failed` | 継続しない | lifecycle stage `reenumerate_parameters`、activate/startへ進まない |

`Invalidated`/`Unsupported`/`Unknown` は byte applicationが完了した事実を消さないが、current/restoredへ昇格しない。scan errorは byte restore後の partial mutationなので rollback不能を明示し、activate/startを行わない。

## 6. host-level lifecycle ordering oracle

integration test plugin自身が hook entryを時系列で independent logへ記録する。`prepare` は host observableな activation hookとして `activate` と記録する。成功順序は setup prefixを除いた restore windowで `stop_processing` → `deactivate` → `restore_state` → `enumerate_parameters` → `activate` → `start_processing` とする。初期 attach時の scan/activationは restore window外の setup noiseなので、oracleは independent log内の `restore_state` を境界として前後を切り出す。parameter notice drainは plugin hookとして観測できないため、順序証拠には含めず、receiptの `parameter_notice_count` と drain実装で扱う。

失敗注入時は、失敗した stageまでの prefixで logが止まることを確認する。restore hook failureでは `stop_processing` → `deactivate` → `restore_state` までを許し、post-restore enumerationと activate/startがないことを確認する。stopped/partial/rollback unavailableは receiptへ正直に出す。receiptが生成した `lifecycle_stage` を読み返すだけの順序証拠は独立 oracleとみなさない。

## 7. composition unit seam/mock endpointの扱い

generation mismatch、endpoint coverage、enumeration statusは integration fixtureだけでは defensive branchを再現しにくい。そこで `composition.rs` 内の非公開 `PublishedPluginStateEndpoints` mockを使い、generation、endpoint list、enumeration statusを直接注入する。mockは `#[cfg(test)]` 内に閉じ、public APIへしない。mockが示すのは composition executor/aggregatorの behaviorであり、production successの代用証拠へ昇格しない。integration fixtureでは production boot/open/reload wiring、restore hook bytes、host-level lifecycle orderingを観測する。

## 8. Evidence JSONL schema

`evidence/sv128/tim04_restore_at_attach.jsonl` は 1 row 1 objectとする。必須 keyは `event`、`case`、`driver`、`verdict`、`lane`、`os`、`arch`、`synvelis_sha`、`observed` とし、caseに応じて `selection`、`admission`、`execution`、`receipt`、`canonical_command`、`exit_code`、`output_sha256` を additiveに持つ。taxonomy追加に伴い `failure_reason`、`failure_causes`、`stream` も additive keyとする。schemaは additiveであり、古いreaderが未知 keyを無視しても意味を変えない。

`verdict` は Pass/Fail/NotRun/Unsupported/InfrastructureFailureを使い、timeout/inconclusive/skip/artifact absentを Passにしない。lane行は canonical command、開始/終了HEAD、exit code、output digestを持つ。evidence/docs-only commitによる final headと measurement HEADの差は fixed-point問題として明示し、measurement surface diff zeroの根拠を記録する。

## 9. 非vacuity基準

各 negative oracleは、少なくとも1回の fault injection、endpoint gap、generation mismatch、non-current enumerationが実際に発生したことを実測 streamで示す。対象は次のとおりである。

- restore hookへ届いた bytes列。bytesが届かない否定 oracleでは invocation countが増えないことも確認する。
- test pluginが記録した lifecycle event sequence。
- mock endpointへ注入した generation、endpoint coverage、enumeration status。
- record receipt streamと top-level receipt。
- fault injection前後の store object状態。

fixed値を expected receiptへ代入して成功とみなす testは Passにしない。faultが一度も発生しなかったことが判明した testは vacuousとして不合格である。

## 10. 既存契約の境界

receiptは additive internal/headless evidenceであり、恒久 wire/API shapeや user-facing surfaceを作らない。既存 project operation、reattach、revision publish、capture quality、RT active、render reproducibility、BitExactの意味を変えない。undo/redo runtime re-apply、copy destination runtime continuity、real ABI/EXT-L3製品受入は本 sliceの非目標である。

## 11. Manifest selection / lifecycle / compositionの既存確定事項

`select_correlated_plugin_state_manifest` が authoritativeである。candidate validationは correlation前に fail-closedで行い、candidate 0件、correlated 0件、legacy unordered/mixed、duplicate key、total ordering不在を区別する。production restore policyは Standard固定であり、Strict/Standard admissionの意味は変えない。

lifecycle executorは `PluginStateCaptureComposition` に置く。順序は generation/control generation一致確認、`StopProcessing`、`Deactivate`、`RestoreState`、parameter notices drain、control dispatchの `reenumerate_parameters`、`Activate`、`StartProcessing`である。pre-restore bytesを保持しないため rollbackはできず、lifecycle mutationがあれば `non_atomic_rollback_unavailable` とする。

bootは `open_boot_project` のあと初期 engineを構成し、project-open/reloadは reattach helperが publish後に同じ restore helperを呼ぶ。policyを複製しない。save用 `bind_for_project` は RT active generationを要求し、restore用 `bind_for_restore` は fresh attach直後の published generationを受け取る。endpoint existenceと RT activationを混同しない。
