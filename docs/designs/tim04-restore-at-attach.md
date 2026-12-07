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

manifest selection と restore admission の authoritative ruleは `crates/synvelis-project/src/plugin_state.rs` に置く。copy materialize は `crates/synvelis-project/src/restore/mod.rs` から同じ selection helperを呼ぶが、copy semanticsや destination runtime continuityは変更しない。app/composition側は candidate collection、production policy選択、endpoint lifecycle execution、receipt統合だけを行い、correlation policyを複製しない。

restore orchestrationは `crates/synvelis-app/src/composition.rs` の `restore_plugin_state_at_attach` 1箇所に置く。project-open/project-reloadは `reattach_product_routing_after_project_switch` から同じ helperを呼ぶ。`project.reload` は open pathを通るため同じ契約になる。native bootは `open_boot_project` のあと初期 engineを compositionするため、boot compositionでも同じ helperを呼ぶ。

## 1. Manifest selection exact semantics

`select_correlated_plugin_state_manifest` が authoritativeである。入力は candidate `(name, bytes)`、project_id、project_revision、optional project_headである。`project_head=None` は snapshot classが head evidenceを持たない場合の head-insensitive correlationであり、保存済み project openで wildcardとして使わない。attach-time production pathは saved revision/headを必ず渡す。

validationは correlation前に fail-closedで行う。visible candidateが malformed、content-derived name不一致、unsupported schemaなら、foreign candidateであっても候補集合全体を invalidとする。これは、壊れた候補を無視して古い manifestを選ぶことを防ぐためである。

correlation後の分類は次のとおりである。

- candidate 0件: `NoCandidates`。
- correlated 0件: `NoCorrelatedManifest`。capture/publish失敗や project HEADだけ進んだ場合はここに落ち、stale bytesを success restoreしない。
- correlated 1件: legacy compatibilityのため ordering keyなしでも選択する。
- correlated複数かつ unordered/mixed: `AmbiguousUnordered`。
- duplicate ordering key: `DuplicateOrderingKey`。
- total orderingなし: `MissingTotalOrdering`。
- 完全な duplicate-free ordering key total orderがある: 最高 keyを選択する。

attach receiptでは `NoCandidates`/`NoCorrelatedManifest` を typed skip、`AmbiguousUnordered`/`DuplicateOrderingKey`/`MissingTotalOrdering`/invalid candidateを failureとする。copy restoreでは従来どおり typed copy errorであり、runtime continuityを主張しない。

## 2. 既定 restore policy

production restore policyは Standard固定とする。理由は、production saveが Standard固定であり、本 sliceが user-facing policy surfaceを作らないためである。Strict/Standard admissionの意味は変えない。

Standardでは `prepare_restore_with_policy` が lifecycle-neutral planを返す。この planは manifest parse/schema validation、recordごとの stable identity admission、blob read/digest verificationを完了しているが、plugin restore hookをまだ呼んでいない。`Apply` planに入った bytesだけが lifecycle executionへ渡る。`Skip` planは既存 `PluginStateRestoreOutcome` を保持し、unsupported、capture failure、missing/corrupt blob、needs rebind、store failureを empty successにしない。

`restore_with_policy` は compatibility direct-port surfaceとして残るが、内部実装も同じ plan preparationを通る。production attach pathはこの direct surfaceを呼ばず、composition側 lifecycle executorを使う。これにより admission policyを2箇所へ複製しない。

BestEffort/degraded は `restored` に昇格しない。restore planは captured recordの `StateCaptureQuality` を execution receiptへそのまま運び、exact-eligibleでない quality（例: BestEffort）が applyされた場合は overall `degraded` / `capture_quality_degraded` とする。`restored` は全 executable captured recordについて exact-eligible capture qualityの verified bytesが lifecycle byte applicationを完了し、parameter enumerationが currentだったという窄い意味だけを持つ。Exact/BitExactではない。

## 3. Quiescence/atomicity receipt

lifecycle executorは `PluginStateCaptureComposition` に置く。processorごとの linearization pointは `HostCommand::RestoreState` である。順序は次のとおりである。

1. generation/control generation一致を確認する。
2. `StopProcessing`。
3. `Deactivate`。
4. `RestoreState`。
5. parameter notices drain。
6. control dispatchの `reenumerate_parameters`。
7. `Activate`。
8. `StartProcessing`。

失敗時 rollbackはできない。pre-restore bytesを保持しないため、partial mutationを元へ戻す atomic restoreではない。receiptの `atomicity` は lifecycle mutationがあれば `non_atomic_rollback_unavailable`、なければ `not_applicable` とする。record receiptの rollbackは、skipや stop前失敗では `not_needed`、それ以外では `unavailable` とする。

失敗分類は次のとおりである。

- `StopProcessing`失敗: plugin mutationへ進んでいないため `not_needed`。
- `Deactivate`以降の失敗: plugin stopped/partial mutationの可能性があり、`rollback=unavailable`。
- parameter drain/re-enumerate失敗: byte restore後の failureであり、exact扱いしない。
- `Activate`/`StartProcessing`失敗: plugin stoppedのまま残る可能性を stageで表す。
- parameter enumerationが `Current`でない: apply済みでも executionを `degraded` に下げる。
- 複数processorで一部だけ apply: execution `partial`、overall `degraded` または integrity failureを伴う場合 `failed`。mixed Unsupported を含む pre-execution skipも partial continuityであり、1件でも apply済みなら overall `restored` へ昇格しない。

rollback不能を atomic successと呼ばない。

## 4. Composition ownership

`compose_product_routing_with_policy` は従来どおり engine/controlを返し、`StatefulRoutingComposition` を長期保有しない。したがって本 sliceは `SessionRoutingEngine` の既存 public API（publish receipt、plugin state handles、control generation、control dispatch連携）を使い、composition-owned `PluginStateCaptureComposition` を restore executorへ拡張する。`crates/synvelis-app/src/engine.rs` は変更しない。

`PluginStateCaptureComposition` は同じ `PluginHost` cell、engine endpoint provider、engine geometryを保持する。save用 `bind_for_project` は従来どおり RT active generationを要求する。restore用 `bind_for_restore` は fresh attach直後の `Published` generationも受け取る。これは endpoint existenceと RT activationを混同しないためである。endpoint state自体は既存 reattach receiptで `published_inactive` のまま報告し、state restore receiptが RT activeを意味しない。

bootは `open_boot_project` が先に projectを開き、その後 `compose_product_routing_with_policy` が初期 engineを構成する。したがって boot compositionで catch-up publishしたあと同じ restore helperを呼ぶ。project-open/reloadでは reattach helperが publish後に同じ restore helperを呼ぶ。policyは複製しない。

## 5. Artifact availability

artifact spec/envは process boundaryだけが読む既存規約を維持する。webview binの empty registryは validな product inputであり、endpointを捏造しない。plugin processorを持つ projectで registryが emptyの場合、restore receiptは `artifact_unavailable` とする。artifact unavailable、unsupported plugin、no endpointを empty successにしない。

headless test fixtureは in-process plugin factoryを rebuildable policy経由で供給する。real ABI fixture、外部プロセス、GUIには依存しない。`SYNVELIS_PLUGIN_ARTIFACTS` の解釈や scan規約は変更しない。

## 6. Receipt additive shape

`ProjectEngineReattachReceipt` に `state_restore: ProjectEngineStateRestoreReceipt` を additiveに追加する。既存の operation、reattach outcome、revision publish、endpoint state/count、pairing stateの意味は変えない。failure receiptでは state restoreを `not_attempted/composition_unavailable` とする。

state restore receiptの分離は次のとおりである。

- `selection`: manifest selection result。
- `admission`: Standard plan preparation result。
- `execution`: lifecycle execution result。
- `verdict`: overall continuity verdict。
- `records`: per-processor lifecycle/parameter evidence。
- `missing_states`: live processorが manifestにない coverage gap。
- `atomicity`/`rollback`: atomicityと rollback不能の事実。

この shapeは internal/headless receiptであり、恒久 wire/API shapeとはしない。project infoへも additiveに `plugin_state_restore` を出すが、project operation成功や reattach成功と mergeしない。

## 7. Evidence JSONL schema

`evidence/sv128/tim04_restore_at_attach.jsonl` は 1 row 1 objectとする。必須 keyは `event`、`case`、`verdict`、`lane`、`os`、`arch`、`synvelis_sha` とし、caseに応じて `selection`、`admission`、`execution`、`receipt`、`detail`、`command`、`exit_code` を additiveに持つ。schemaは additiveであり、未知 keyを古い readerが無視しても意味を変えない。

`verdict` は Pass/Fail/NotRun/Unsupported/InfrastructureFailureを使い、timeout/inconclusive/skip/artifact absentを Passにしない。lane行は canonical command、開始/終了HEAD、exit code、output digestを持つ。evidence/docs-only commitによる final headと measurement HEADの差は fixed-point問題として明示し、measurement surface diff zeroの根拠を記録する。

## 失敗時の判断

artifactなし、endpointなし、manifestなし、capture失敗、HEADのみ進行、missing/corrupt blob、ambiguous candidateをすべて silent successにしない。新規 projectの saved manifest不在だけは正常 typed no-opとし、open/reloadの異常と区別する。

copy materializeは runtime continuityではない。selection helper共有によっても `tim04_vcs_history_manifest_correlation` の semanticsを変えない。
