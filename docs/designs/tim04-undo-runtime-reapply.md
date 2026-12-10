---
id: "DESIGN-Sv128Tim04UndoRuntimeReapply01"
type: "design"
status: "approved"
title: "sv128 TIM-04 undo/redo runtime re-apply design"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  implements:
    - "docs/specs/tim04-undo-runtime-reapply.md"
---

# sv128 TIM-04 undo/redo runtime re-apply design

## 責務境界

`ControlsUi::undo/redo` は従来どおり project contentと control truthを復元し、`ProjectSession` は engine revision publicationを行う。本 sliceの production orchestrationは `syn.project.undo` / `syn.project.redo` を処理する `ui_ops` に置く。opは undo/redo前に endpoint evidenceを captureし、content成功後・`ui_pump`前に composition rootの `restore_plugin_state_after_undo_redo` を呼ぶ。

direct `ProjectSession::undo/redo` は low-level content+engine publication seamとして残す。app op pathを通らない呼び出しに runtime continuity保証を主張させない。これは production wire経路だけを対象にする本 sliceの境界であり、evidenceへ明記する。

selection/admission/planningは `synvelis-project`、lifecycle executionは composition-owned `PluginStateCaptureComposition::execute_restore_plan`、top-level集計は `finalize_state_restore_execution` を authoritative implementationとする。undo/redo専用の restore executorや lifecycle規則は複製しない。

## Recreation detection

op前後に次を観測する。

- live project routing processor集合。
- published/active routing generation。
- generation-scoped `PluginStateEndpoint` の processor、host handle slot、handle generation。

判定規則は次のとおりである。

1. after projectに target processorがなければ restore対象なしである。
2. target processorが before projectになかった、before endpointがなかった、または before/after endpoint identityが変わった場合は `recreation_observed` とする。
3. 全 target processorの endpoint identityが同一なら `no_recreation_observed` とし、manifest selectionや restore hookへ進まない。
4. target processorの after endpointがない場合は `unproven` とし、fail-closedに bytesを適用しない。

generation前進だけでは recreationとみなさない。逆に endpoint handleが継続した parameter/content-only undoを generation変化だけで re-apply対象にしない。

## Provenance selection

undo/redo後の `session.live_content_provenance()` を使う。`ManifestCorrelation::Selected` の場合だけ storeからその nameの manifest bytesを読み、次をすべて照合する。

- content-derived manifest name。
- provenanceに記録された SHA-256 digest。
- schema version。
- project id。
- target `SavedContentState` の revision/head。

`Unsaved`、`NotCaptured`、`Ambiguous`、`Unknown` は個別の typed reasonで終了する。`Ambiguous` では ordering keyを使った一意化をしない。`Selected` でも bytes/metadataが provenanceと食い違えば `undo_redo_provenance_invalid` とする。

## Receipt vocabulary

`ProjectUndoRedoStateRestoreReceipt` は internal/headless evidenceであり、stable wire/API shapeではない。保持する値は次のとおりである。

- `operation`: `undo` / `redo`。
- `before_revision` / `after_revision`。
- `content_outcome`: op pathで content undo/redoが成功した事実。runtime failureで巻き戻さない。
- `before_generation` / `after_generation`。
- `recreation`: `recreation_observed` / `no_recreation_observed` / `unproven`。
- `endpoint_transitions`: processorごとの before/after handle identity。
- `state_restore`: selection、admission、execution、per-record outcome、parameter enumeration、atomicity、failure causesを持つ既存 restore receipt。

`ProjectEngineReattachOperation` に `Undo`/`Redo` を additiveに追加し、nested executor receiptの operationをevent kindと一致させる。Boot/New/Open/Reloadの意味は変えない。

## Quiescence evidenceの限界

現行 engineは `Rc<RefCell>` の caller-driven headless control planeである。restoreは published generation endpointへ stop→deactivate→restore→drain/re-enumerate→activate→startの順で実行されるが、OS audio driverがquiescentだった証拠ではない。receiptとevidenceでは control-plane serializationと lifecycle順序だけを主張し、RT activeや real driver safetyとは分離する。

## D03 fixture設計と制約

D03が要求する ideal fixtureは valid manifest、valid provenance、live binding mismatchである。しかし現行 production endpoint bindingは host instanceの実 descriptorを independent queryせず、project routing bindingを `PluginStateHost::bind` の live identityとして渡す。このため host実体だけが project bindingと異なっても、production admissionへ mismatchとして現れない。project binding自体を undo targetと異ならせると provenance targetも変わり、valid manifest + valid provenance + mismatchを同時に構成できない。

したがって D03 production integrationは本 sliceでは Unsupported/NotRunとする。stable authored identity admission自体の unit oracleは既存 `crates/synvelis-project/tests/plugin_state.rs` の descriptor/version/capability mismatch laneで非回帰確認し、production Passと混同しない。この制約を evidenceへ記録する。

## D04/D05/D08 fault設計

- D04は unchanged contentの no-capture saveによる provenance re-scanを使い、複数 valid manifestが同一 revision/headへ correlationする状態を作る。single selected positive controlを D02とし、candidate malformed/digest mismatchで落ちる fixtureを ambiguity Passにしない。
- D05は実 bundle storeの blob fileを削除または digest不一致 bytesへ変更する。fault前に同じ bytesを readbackし、fault操作自体が成功したことを確認する。
- D08は test pluginの `restore_state_seen`後だけ `enumerate_parameters` が `Err` を返す明示 fault armを使う。PR #922の unit seamが検証した lifecycle-neutral executorと同じ `execute_restore_plan` を production undo wiringでも通ることを integrationで示す。ruviformに存在しない `ParameterEnumerationStatus::Failed` は constructしない。

## 非vacuity基準

各 testは少なくとも次の実測値を持つ。

- recreation/no-recreation endpoint transition。
- restore hook bytesまたは不到達。
- independent lifecycle sequence。
- fault注入前後readまたは fault arm観測。
- receipt verdict/stage/failure reason。

固定 receiptだけを assertした Pass、fault未発生、positive control欠落を認めない。

## Evidence JSONL schema

1行1 objectとし、少なくとも `event`、`case`、`verdict`、`lane`、`os`、`arch`、`synvelis_sha`、`observed`、`receipt` を入れる。raw lane artifactは `lane名.log.txt` と `lane名.exit` に captureし、hashは hook通過後の最終 byteで計算する。前段 evidenceを写し替えず、実 test/lane出力から生成する。
