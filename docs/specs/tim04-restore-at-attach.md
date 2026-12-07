---
id: "SPEC-Sv128Tim04RestoreAtAttach01"
type: "spec"
status: "approved"
title: "sv128 TIM-04 restore-at-attach"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# sv128 TIM-04 restore-at-attach

## What Should Be Built

boot、project-open、project-reload の fresh attach 時に、保存済み plugin-state manifest を runtime plugin instance へ適用する production wiring を提供する。本仕様は Issue #128 全体の完了ではなく、restore-at-attach partial slice と、その receipt hardening sliceを固定する。

対象は次の 4 段階である。

1. bundle の plugin-state store から immutable manifest candidate を走査する。
2. project identity、saved revision、saved head、ordering key、manifest validation に基づいて canonical manifest を 1 件選択する。
3. production save と同じ Standard restore admission で lifecycle-neutral restore plan を準備する。
4. composition-owned host/endpoint pairing 上で stop、deactivate、byte restore、parameter notice drain、parameter re-enumeration、activate、start を実行する。

`restore_with_policy` の direct port restore を production restore と呼ばない。production restore は lifecycle orchestration を通る。copy/history materialize は runtime continuity ではなく、manifest selection helperを共有しても copy semantics を変更しない。

## Manifest selection requirement

selection の authoritative rule は `synvelis-project` 側 1 箇所に置く。app/composition は同じ correlation policy を複製しない。selection は永続化済み metadataだけに基づき、save時の in-memory provenance を要求しない。

- candidate は content-derived name と bytes が一致し、schema version が現在値でなければならない。
- project_id、saved project revision、saved project head が一致するものだけが correlated candidateである。
- 1件一致は ordering key がなくても legacy compatibility として選択できる。
- 複数一致では、全候補が duplicate のない positive ordering keyを持つ場合だけ最高 keyを選ぶ。
- legacy unordered set、ordered/unordered mixed set、duplicate key、total ordering不在は fail-closed selection failureである。
- candidate 0件と、candidate はあるが correlation しない場合を区別する。
- project save成功後に plugin-state capture/publishが失敗した場合、または project HEADだけが進んだ場合は、stale stateを silent successで restoreしない。correlationしない typed skipとして表す。
- invalid、ambiguous、duplicate ordering、unsupported schema は selection failureであり、no candidatesや no correlated manifestと混同しない。

## Admission requirement

production restore policyは Standard固定とする。production saveが Standard固定である現行と一致させ、user-facing Strict/Standard policy surfaceは作らない。Strict/Standard admissionの意味は変更しない。

Standardでは manifest 全体を atomic admission rejectionせず、recordごとに次を typed skipまたは apply planへ分類する。

- captured recordでstable identityが一致しない場合は `NeedsRebind`。
- blobがない、破損している、または読めない場合は `Missing`、`Corrupt`、または typed store failure。
- save時に unsupported/failedだった blob-less recordは `Unsupported` / `NotCaptured`。
- captured recordで identityと blob digestが検証できたものだけが byte application planに入る。

Strict admissionの既存契約（whole-manifest fail-closedとblob preflight）は regressさせない。

## Lifecycle and atomicity requirement

byte applicationは非RT control planeでだけ行う。RT callbackから filesystem IOや state restoreを呼ばない。processorごとに stop、deactivate、restore state、parameter notice drain、parameter re-enumeration、activate、start の順で実行する。parameter re-enumerationは control dispatch authoritative pathを通り、direct parameter writeや stale surfaceを restore successと混同しない。

plugin state restoreは multi-processor atomicではない。pre-restore bytesを保存しないため rollback不能である。stop後の失敗で pluginが停止したまま残る場合、partial processor restore、parameter enumeration mismatchを exact/restoredへ昇格しない。receiptは少なくとも次を区別する。

- lifecycle未実行、完了、失敗stage。
- parameter enumerationが current、invalidated、unsupported、unknown、failedのいずれか。
- rollbackが不要だったのか、rollback不能だったのか。
- 1件も applyされなかったのか、一部だけ applyされたのか、全 executable recordが applyされたのか。

## Receipt taxonomy requirement

project operation success、engine re-attach success、state restore successは1つの booleanへ潰さない。project-switch reattach receiptへ additive に `state_restore` objectを統合する。endpoint rebind/catch-up publishと plugin state bytes re-applyを区別する。

state restore receiptは internal/headless additive evidenceであり、恒久 wire/API shapeではない。少なくとも次を区別する。

- operation: boot/new/open/reload。
- selection: not attempted/not applicable/selected/no candidates/no correlated manifest/invalid or ambiguous/failed。
- admission: not attempted/not applicable/Standard planned/manifest invalid/store failed。
- execution: not attempted/not applicable/applied/partial/failed/degraded。
- record capture quality: manifestに保存された achieved qualityをそのまま運び、BestEffort等を exact/restoredへ昇格しない。
- overall verdict: no-op/skipped/restored/degraded/failed/unavailable/not attempted。
- manifest name、manifest digest、ordering key、generation、per-record outcome、missing processors、typed failure reason。
- additive `failure_causes`: pre-execution typed outcome、endpoint/binding rejection、lifecycle stage、parameter enumeration、capture quality、missing live coverageを processor単位で保持する。

top-level `failure_reason` は per-record exact causeを潰さない。`NeedsRebind` と stable identity/binding coverage problemは `binding_unavailable` 系、missing blobは `blob_missing`、corrupt blobは `blob_corrupt`、store read failureは `store_failed` とする。単一 causeなら exact causeを写し、混合 causeなら deterministic priorityまたは additive cause summaryで exact causeを消さない。`partial_restore` は partial continuityの事実を示す語であり、exact causeの代替にしない。

`restored` は exact-eligible capture qualityを持つ全 executable recordについて lifecycle byte applicationと current parameter enumerationが観測されたことだけを意味する。BestEffort等の non-exact capture qualityや mixed Unsupported partial continuityは `degraded`/`partial` に留める。project save success、endpoint active、RT active、render reproducibility、Exact、BitExactを意味しない。

## Endpoint/generation/parameter requirement

endpoint listに対象 processorがない、coverage gapがある、endpoint setが空、または選択 generationと control surface generationが一致しない recordは、empty successや restoredへ昇格せず typed unavailable/degraded/partialに落ちる。bytesが restore hookへ届かないことを独立 oracleで確認する。stable identity missing、mismatch、project binding unresolvedは endpoint/store failure語彙へ混ぜず、binding unavailable系に分類する。

post-restore re-enumerationが `Invalidated`/`Unsupported`/`Unknown` の場合、byte applicationを取り消せないため activationは継続してよいが overallを degradedにする。scan errorまたは `Failed` の場合は activate/startへ進まず、停止した stageと rollback不能を記録する。

host-level lifecycle orderingは receipt self-reportだけで判断しない。test pluginが `stop_processing`、`deactivate`、`restore_state`、`enumerate_parameters`、`activate`、`start_processing` の hook entryを independent logへ記録し、成功順序と失敗時 prefixを検証する。初期 attach時の setup scan/activationと restore時の re-enumerationは、restore byte applicationを境界に区別する。

## Operation-specific requirement

`project_new` では saved manifest不在は正常な typed no-op/skipであり、open/reloadの missing/corrupt/failureと区別する。processorを持たない projectも typed no-opである。

boot compositionが saved projectを開いたあとに初期 engineを構成する経路では、open/reloadと同じ selection/admission/execution/receipt語彙を使う。bootだけ別 policyを複製しない。webview/headlessで artifactや endpointがない場合は empty successではなく typed unavailable/skipped/failureとする。plugin artifact path/envの解釈は process boundaryだけに保持する。

## Non-goals

- undo/redo runtime re-apply、VCS/copy destination runtime restore、恒久 wire/API shape、UX/history surface。
- user-facing Strict/Standard policy surface。
- real ABI/EXT-L3、commercial plugin、GUI/native editor、macOS/Linux runtime、offline/export matrix。
- ruviform upstream変更、依存更新、CI/mise変更。
- copy materializeの runtime continuity化。
- Windows Virtual-first製品受入や Issue #128 全体の close。

## Acceptance mapping

本 sliceの acceptanceは、canonical selection/admission、production boot/open/reload wiring、lifecycle execution、exact receipt taxonomy、endpoint/generation/parameter/lifecycle independent oracle、focused project/app oracle、canonical lane、evidence記録である。Issue #128 の製品受入や Save/Reload/Offline/Crash matrix完了を主張しない。
