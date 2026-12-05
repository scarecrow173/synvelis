---
id: "DESIGN-Sv128Tim04SavePathWiring01"
type: "design"
status: "approved"
title: "sv128 TIM-04 plugin-state save-path wiring design"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  implements:
    - "docs/specs/tim04-save-path-wiring.md"
---

# sv128 TIM-04 plugin-state save-path wiring design

## 責務境界

`crates/synvelis-project` は plugin-state の quality model、manifest/blob/HEAD persistence、publish reconcile を所有する。`DirectoryPluginStateStore` は `<root>/manifests`・`<root>/blobs`・`<root>/HEAD` の内部 layout を所有し、`PluginStateSession` は capture record から manifest publish までの ordering と Strict quality gate を所有する。

`DirectoryBundleStore` は project bundle layout の ownerである。本 slice では `plugin-state/` subtree の位置を bundle store が知る設計にし、app が `<bundle>/plugin-state` という path 文字列を組み立てない。bundle store は plugin-state store factoryを公開し、app はその factoryから `DirectoryPluginStateStore` を取得する。snapshot/sidecar の保存意味論、`HEAD.lock` CAS、restore implementationは変更しない。

`crates/synvelis-app` は production save operationの orchestration を所有する。`composition.rs` は composition-owned `PluginHost` と active generation endpointの対応を作り、`app.rs` は project save が着陸した revision/headを使って `PluginStateSession` を駆動し、receiptを wire JSONへ変換する。`synvelis-player` の `PluginStateHost` は既存 adapterであり、この sliceでは変更しない。

## Capture composition

production composition rootは、legacy unified engineと split control engineのどちらを attachする場合も、engineを構成したのと同じ `Rc<RefCell<PluginHost>>` を plugin-state capture compositionとして appへ登録する。parallel host、fake state、別 process の state sourceは作らない。project new/openで session/engineを破棄するとき、capture compositionも一緒に破棄する。

capture compositionは routing generation を直接 external inputとして受け取らない。save時に engine receiptを読み、`RoutingActivationState::Active { generation }` の generationだけを対象にする。publish済みでも activeでない generation、stale generation、engine receiptのない状態では captureしない。active generationがあれば `plugin_state_handles(generation)` が vend する endpointを使う。

endpoint bindingは saveごとに新しい `PluginStateHost` adapterへ行う。project routing processorと endpointの一致だけを bindし、projectに存在しない endpointは captureしない。これにより、前回 saveや retired generationの bindingを引きずらない。endpointが project processorを指さない場合は coverage issueに記録する。project processorに endpointがない場合は adapterへ bindせず、`PluginStateSession` がその processorを `Failed(Unavailable)` として記録する。

processor bindingが `Resolved` でない場合、または stable plugin instance identityと processor bindingの `PluginRef` が一致しない場合も adapterへ bindしない。identity mismatchを capture成功へ昇格しない。endpoint側だけに存在する processor、project側だけに存在する processor、identity mismatchは coverage issueとして receiptへ残す。

## Save ordering

`project_save_inner` の orderingは次のとおりである。

1. project controllerが `DirectoryBundleStore` へ snapshotを保存し、`SavedState` を返す。
2. library jobs sidecarと plugin dock sidecarを保存する。
3. VCS向け project file `main.json` を saved HEAD bytesで更新する。
4. 1〜3がすべて成功した場合だけ、live projectと active capture compositionを検査する。
5. capture可能なら `PluginStateSession` が capture、blob publish、manifest publish、HEAD update、必要な readback reconcileを実行する。
6. plugin-state receiptを session stateへ保持し、`project_info` JSONへ含める。

この orderingにより、project saveや sidecar saveが失敗した場合は新しい plugin-state manifestを publishしない。plugin-state publishが失敗した場合でも project HEADはすでに着陸しているため、appは project saveを undoせず、receiptの `status=failed` で部分失敗を表す。project save成功、plugin-state capture/publish失敗、Strict rejectを一つの booleanへ潰さない。

capture自体は project snapshot publishのあとに行う。project save前に captureすると、saveが CAS conflictや sidecar failureで失敗したときに landed headへ相関する manifestを作れない。save後 captureでは project revisionは変わらず、manifestは landed `SavedState.revision/head` を正確に記録できる。captureと project snapshot publishのあいだに plugin内部状態が変わる可能性はあるが、その一貫性は save pathが捏造せず、capture qualityが `Coordinated`/`Quiescent`/`BestEffort` として観測する対象である。

## Publish and failure semantics

`PluginStateSession::save` の既存 orderingを使う。capture all、manifest構築、Strict quality gate、blob publish、manifest publish、HEAD update、indeterminate reconcileの順であり、app側で順序を複製しない。`Standard` policyでは `Unsupported`、typed `Failed`、`BestEffort` を含む manifestも publishできる。これらは conditional save evidenceであり、exactnessではない。

`PluginStateError::Store` は receiptの `failure.kind=store` にする。`ReadbackFailed` は `failure.kind=readback` とし、publish errorと readback errorを区別する。manifest serialization failureは `failure.kind=manifest` とする。`QualityRejected` は `status=quality_rejected` とし、manifestを publishしない。`detail` は診断文字列だが、status、failure kind、store operation、capture failure kindは typed enumで判別できる。

indeterminate blob publishは manifest publish前に blob readbackで reconcileする。indeterminate manifest publishまたは HEAD updateは HEADと manifest bytesの readbackで reconcileする。reconcileできた receiptだけ `reconciled=true` とする。orphan blobが残り得るが、HEADがその blobを参照する manifestを指さない限り成功証拠にしない。

## Receipt representation

app内の receiptは typed structとして保持し、JSONへの変換は `project_info` の一箇所に集約する。`saved` booleanや quality summaryへ縮退しない。per-record outcomeは `PluginStateRecord` のserde shapeを使い、capture quality、failure kind、blob digest、blob lengthを保持する。coverage issueも enumで表し、JSONでは `kind` tagで判別できる。

`plugin_state` fieldは saveが実行された process内では `syn.project.save` と `syn.project.info` の両方に現れる。project openで過去 receiptを読み戻す機能はないため、open直後は fieldを付けない。この fieldは additiveであり、既存の `name`、`project_id`、`revision`、`ppqn`、`saved`、`store` の意味を変えない。

## Quality policy boundary

production wireは parameterlessなので、本 sliceの `syn.project.save` は `StateQualityPolicy::Standard` を使う。`Strict` の fail-closed semanticsは `PluginStateSession` と既存 testに残る authoritative boundaryであり、appで別実装しない。Strict opt-inを wireへ公開するには `service.rs`/`binding.rs` の変更が必要であり、本 sliceの lease外なので行わない。

## RT boundary

capture、filesystem IO、manifest publishは `syn.project.save` の control planeで実行する。RT callback、engine run loop、audio threadからは呼ばない。本 sliceは quiescenceのために新しい RT stop機構を追加しない。`PluginStateHost` が観測する lifecycle/agreement evidenceが qualityを決め、appは qualityを昇格しない。

## Undo/history recreation semantics

undo/redo/history navigationで削除済み plugin instanceを再生成しても、保存済み stateを暗黙に再適用しない。再生成後の host runtime instanceと graph generationは capture時と別であり、stable descriptor/version/capability revisionが一致しても、ユーザーが期待する undo atomicityと plugin内部状態の同一性を別個に証明しなければならない。その証明がない限り、state lossを隠して `Restored` と表示することは許されない。

本 sliceは production Undo/History implementationを行わない。後続 implementationは、少なくとも instance recreationが発生したこと、保存 stateが適用されなかったこと、またはre-applyを行った根拠となる stable identity/capability/atomicity条件を receiptへ表す必要がある。

## VCS/copy interaction

`plugin-state/` treeは project bundleの一部であり、copy restoreは既存の `RestorePluginStateSource`/`DirectoryPluginStateStore` 契約で manifestと blobを verbatim copyする。本 sliceは copy implementationを変更しない。VCS backendが対象にする project fileは `main.json`であり、plugin-state objectを個別に commit identityへ組み込む仕組みは追加しない。

copy restoreの manifest selectionは project id/revision/headの correlationに依存する。production saveはこの correlationを満たす manifestを作るが、同一 revision/headで plugin stateだけが変化した複数 saveを区別する ordering keyは schema v1に存在しない。distinct manifestが複数残った場合は copy restoreが ambiguous failureを返す。この制限を mutable HEADで解決したように見せない。

## Deferred concerns

- restore-at-attach full reload、boot project attach-time restore、project open/new後の engine re-attach。
- offline render実行と `PluginStateRecipe` への production producer接続。
- Strict opt-inの `syn.project.save` wire公開。
- Undo/History/Copy Restore production implementationと evidence。
- real ABI artifactを使う artifact-dependent lane、real-machine/3OS/GUI/EXT-L3受入。

## 検証結果（実装後同期）

実装は本設計どおり: composition root が同一 `PluginHost` cell の capture composition を install し、`project_save_inner` は project/sidecar/project file 着陸後にのみ `PluginStateSession` を駆動する。receipt は `PluginStateSaveReport` として typed に保持され JSON 変換は `project_info` 一箇所。検証正本は `evidence/sv128/tim04-save-path-wiring.md`。
