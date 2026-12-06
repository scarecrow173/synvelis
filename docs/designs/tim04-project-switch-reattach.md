---
id: "DESIGN-Sv128Tim04ProjectSwitchReattach01"
type: "design"
status: "approved"
title: "sv128 TIM-04 project-switch engine re-attach design"
created: "2026-12-06"
updated: "2026-12-06"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  implements:
    - "docs/specs/tim04-project-switch-reattach.md"
---

# sv128 TIM-04 project-switch engine re-attach design

## 責務境界

authoritative orchestration は `crates/synvelis-app/src/composition.rs` の `reattach_product_routing_after_project_switch` 1箇所に置く。`project_new_inner` と `project_open_inner` は workspace/store/bundle path の差替と session-scoped evidence clearを所有し、runtime pairing policyを複製しない。両者は同じ composition root helperを呼び、`project.reload` は open pathへ operation=`reload` を渡す。

process boundaryの binだけが環境変数を読む。`synvelis-native` は `SYNVELIS_PLUGIN_ARTIFACTS` を parseした artifact spec listを closureへ captureし、registry load/scanは rebuildのたびに行う。`synvelis` webview binは `ProductRoutingReattachPolicy::empty()` を使う。library/compositionは `std::env`を読まない。

## Registry rebuild policy

`ProductRoutingReattachPolicy` は `Rc<dyn Fn() -> Result<ProductPluginComposition, ProductPluginRegistryRebuildError>>` を保持する。`ProductPluginComposition` は in-process factory、out-of-process route、TIM-03 boundary declarationの入力集合である。boot composition時に一度 rebuildし、nativeの explicit artifact fail-closed意味論を boot時にも維持する。project switchでは同じ closureを再度呼ぶ。

factory trait objectは cloneできないため、bootで consumeした `Vec<ProductPlugin>` を保存して再利用する設計は不採用とした。artifact specは clone可能であり、native boundaryの rebuildable inputとして適する。out-of-process route tableや live MIDI ownerの再構成拡張は本 sliceの対象外だが、入力集合の型は将来ではなく既存 composition APIと同じ三要素として表す。

## Composition pairing

re-attachは `compose_product_engine` を通し、既存の `finish_composition` と同じ pairingを使う。すなわち、composition-owned `PluginHost`、control report drain、`PluginStateCaptureComposition`、`SameInstancePluginEditorHost` を同じ host/engine generationへ installする。parallel hostや別 capture sourceは作らない。

engine attach自体が旧 drain/capture/live input pairingを clearする既存契約に、composition-owned editor host pairingの退役を同じ責務として加える。appは production compositionがinstallした same-instance adapterかどうかを pairing ownershipとして保持し、project/session boundaryまたは engine attachでそのadapterだけを clearする。registry rebuild failure、media root unavailable、host composition failureでは attachへ進まないため、appが project boundaryで clearした状態のままになる。これにより stale/partial pairingを残さない。独立に注入されたtest/driver adapterを composition pairingと偽って receiptへ報告しない。

## Plugin dock restore ordering

PD-07 sidecarのparse自体は bundle readなので従来どおり open pathで行うが、panel restoreの instance validationは re-attach完了後に延期する。`restore_plugin_docks` は `SameInstancePluginEditorHost` 経由で現在 generationの endpointだけを照合するため、順序をこの形に固定しないと前 generationの `PluginHost` cellへ到達できる。re-attach failure時は composition pairingがないため、panel logical stateを stale hostへ誤って acceptせず reject evidenceへ落とす。

## Catch-up publish and runtime identity

fresh engineには過去 revisionの publish historyがない。revision番号が同じでも semantic no-opにできないため、re-attach後に現在の committed project/revisionを `EnginePort::on_project_revision` で一度明示publishする。publish receiptが `Published`でも RT activeではない。receiptの endpoint stateは `published_inactive` とし、`Active`は RT observation receiptだけにする。

`product_engine_config` の runtime instanceは project switchごとの fresh runtimeを区別するため、process-local monotonic counterから採番する。generation番号は runtime instance内でだけ意味を持つ既存契約であり、旧 runtimeの generationと新 runtimeの generationを同一視しない。clock epochと engine config generationは現行 product geometryの固定値を維持する。これは engine設定や clock sourceを変更しないためである。

## Failure atomicity

採用案は project operation成功と runtime re-attach成功の分離である。content/store loadが成功し、re-attachだけが失敗した場合でも project operation自体は成功し、応答の `engine_reattach` が `not_attached` と typed reasonを返す。これにより project openを runtime failureで rollbackしたように見せかけない。一方、re-attach failureを黙って successにしない。

`degraded` は engine/pairing install後に catch-up publishだけが成立しなかった場合である。この場合 engine attachedの事実と publish failureを分ける。activation state `failed` / `blocked` または typed prepare errorは `revision_publish=failed` に写像し、単なる未到達 `not_published` と混同しない。`not_attached` は registry/media/compositionのいずれかで attach前に停止した場合である。

## Receipt representation

receiptは JSON additive field `engine_reattach` として既存 `name`/`project_id`/`revision`/`ppqn`/`saved`/`store`/`plugin_state` を変更せず追加する。pathを含めないのは sensitive-data ruleと wire最小化のためである。registryの個別 artifact identityや diagnostic detailはログ/起動errorに残し、receiptでは typed enumに落とす。

## Alternatives

- project operation自体を失敗にする案: runtime failureで content openを巻き戻したように見えるが、workspaceは既に差し替わっており atomicityを偽装するため不採用。
- engineを再構成せず clone/再利用する案: factory/host/generationの stale pairingを作るため不採用。
- 初回 project revisionまで publishを待つ案: open時点で endpointが bindされず、TIM04-UH-B00の endpoint rebind oracleを満たさないため不採用。
- boot時のprojectへも自動publishする案: 既存 boot composition契約と `pc_c4` の publish前証拠を広く変えるため本 sliceでは不採用。catch-up publishは project switch re-attachに限定する。
