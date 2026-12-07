---
id: "SPEC-Sv128Tim04UndoRuntimeReapply01"
type: "spec"
status: "approved"
title: "sv128 TIM-04 undo/redo runtime re-apply"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# sv128 TIM-04 undo/redo runtime re-apply

## What Should Be Built

production の `syn.project.undo` / `syn.project.redo` で project content undo/redo が成功し、engine revision publicationが完了した後、`ui_pump` 前に plugin-state runtime re-apply orchestrationを実行する。対象は headless production op pathであり、processor deletion undo/redoや insertion redoのように runtime plugin instance recreationを伴う場合に、保存済み bytesを conditional に再適用する。

本仕様は Issue #128 全体や TIM04-UH-W01 stable wire/API、TIM04-UH-U01 UX、TIM04-UH-R01 real ABI/EXT-L3の完了条件ではない。`syn.project.undo` / `redo` responseの既存 boolean contractは維持し、continuity receiptは additive/internal/headless evidenceとして `project_info` diagnosticsに残す。これを安定 wire契約と宣言しない。

## Orchestration requirement

- op pathは recorder session activeを従来どおり拒否し、empty historyの `false` を従来どおり返す。
- content undo/redoが成功した場合だけ orchestrationを実行する。runtime restore failure/no-applyで content undo/redoを巻き戻さない。
- direct `ProjectSession::undo/redo` は low-level content+engine publication seamとして残し、production continuity保証は `syn.project.undo/redo` op pathに置く。
- restoreは非RT control planeで行い、RT callbackから filesystem IOや plugin-state restoreを呼ばない。
- restore executionは attach-time restoreと同じ lifecycle-neutral executorを使い、同じ lifecycle規則を複製しない。

## Recreation detection requirement

recreationは operation名や generation進行だけで決めない。undo/redo前後の live project processor集合と generation-scoped endpoint handle identityを比較する。

- target processorが operation前の projectになかった、または endpointが新規/置換された場合は recreation observedである。
- 全 target processorが同一 endpoint handle identityを保つ場合は no recreation observedであり、restore hookを呼ばない。
- target processorに post-operation endpointがないなど判定不能な場合は fail-closedに no-applyとし、typed unknown/unproven evidenceを残す。
- generationが進んだだけでは recreation evidenceにしない。

## Provenance and manifest selection requirement

undo/redoでは restored target contentの live `HistoryContentProvenance` を使う。現在の `controller.saved()` や最新HEADへの fallbackは禁止する。

- `ManifestCorrelation::Selected` のみ manifest name/digestを候補として使う。
- storeから読んだ bytesの content-derived name、SHA-256 digest、schema version、project id、saved revision、saved headを照合する。不一致は provenance invalidとして fail-closedにする。
- `Unsaved`、`NotCaptured`、`Ambiguous`、`Unknown` では bytesを restore hookへ届けず、それぞれ typed reasonを receiptへ残す。
- 複数 valid manifestの orderingを推測して一意化しない。
- production restore admission policyは既存 attach pathと同じ Standard固定とする。Strict/Standard user-facing surfaceは作らない。

## Receipt requirement

receiptは project content outcomeと runtime state restorationを分離する。additive/internal evidenceとして少なくとも event kind、before/after live revision、before/after generation、endpoint transition、recreation classification、manifest selection/admission、per-instance execution outcome、parameter enumeration、atomicity、typed loss reasonを保持する。atomic rollbackは存在しないため、一度 lifecycleが始まれば `non_atomic_rollback_unavailable` を隠さない。

現行 headless engineは caller-driven control planeであり、OS audio driverや external RT threadは存在しない。したがって receiptが主張できるのは published generationへの restore-before-activationと control-plane serializationまでである。OS audio driver quiescence、RT active、BitExact、atomicityを意味しない。

## Honest acceptance oracle

- D01: recreationのない content edit undoで endpoint/handleが継続し、restore hook呼出0、receiptが no-recreation/no-opを示す。
- D02: undoとredoそれぞれで recreationが起き、exact-eligible fixtureの saved bytesが independent restore logへ byte一致で届き、lifecycle順序と receiptが restored/appliedを示す。
- D03: valid manifest + valid provenance + live binding mismatchでは stable authored identity admissionが bytesを止める。現行 production endpoint bindingは project bindingを live identityとして引くため、host実体だけが project bindingとずれる integration fixtureは構成できない。production integrationは Unsupported/NotRunとし、unit admission oracleと混同しない。
- D04: provenanceが複数 valid manifestを Ambiguousとする fixtureで orderingを推測せず no-applyする。
- D05: blob missing/corruptでは pre-execution planningが typed failureとなり、restore hook未到達である。
- D08: re-enumerate Errでは bytes到達後に activate/startへ進まず、stage、enumeration failure、rollback unavailable、content successとの分離を示す。

いずれも skip/ignored/artifact absent/fault未発生/positive control欠落を Passにしない。
