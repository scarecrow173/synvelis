---
id: "SPEC-Tim04RestoreAdmission01"
type: "spec"
status: "approved"
title: "TIM-04 restore admission"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 restore admission

## What Should Be Built

Issue #128 の TIM-04 sliceとして、Plugin State Snapshot の restore 側に admission boundary を設ける。保存済み manifest を読んだだけでは plugin へ bytes を適用せず、現在の project binding と live plugin binding が capture 時の stable identity と一致する場合に限り restore を許可する。

restore policy は既存の `StateQualityPolicy` を再利用する。`Standard` は従来の conditional restore を維持し、record ごとの結果を receipt に残す。`Strict` は exact restore を要求する caller のための追加経路であり、manifest 全体を admission 評価してから restore を開始する。既存 `PluginStateSession::restore` は `Standard` へ委譲し、現在の caller の API と意味論を変えない。

## Identity admission

stable identity は capture 時 binding の `descriptor`、`version`、`capability_revision` であり、次の両方と一致しなければならない。

1. 現在 project の `ProcessorBinding::Resolved(PluginRef)`
2. 現在 live の `PluginStatePort::describe`

`host_runtime_instance` と `graph_generation` は process restart や graph re-publication で変わる runtime fact であり、通常 reload を拒否する根拠にしない。`project_revision`、`stored_at`、`project_id` も本 slice の acoustic identity に含めない。

missing captured binding、removed processor、unresolved project binding、absent live binding、descriptor/version/capability mismatch は `NeedsRebind` として可視化する。該当 record の blob read と `PluginStatePort::restore` を行わず、silent substitution を防ぐ。

## Strict admission

`Strict` では、1件でも `PluginStatePort::restore` を呼ぶ前に manifest 全体を評価する。BestEffort、Unsupported、Failed、missing live-processor coverage、duplicate processor record、coverage/count inconsistency、identity admission failure を typed session error `RestoreAdmissionRejected` にする。admission rejection では部分的な plugin mutation が起きない。

count equality は coverage proof ではない。duplicate record が missing coverage を隠せるため、manifest record 数だけでなく distinct processor 数と live processor 数を比較する。

blob corruption、missing blob、store denial、Unsupported/NotCaptured、missing_states の従来の typed behavior は変えない。Strict admission を通過した後の blob integrity や port failure は従来どおり per-record outcome であり、admission rejection の atomicity を意味しない。

## Out of scope / non-claims

- `PluginStateManifest` schema version、Project schema、canonical render recipe shape は変更しない。
- RT callback や state-save path に filesystem IO を追加しない。
- production composition-root への Strict restore policy exposure、real ABI/app GUI/EXT-L3、offline render 実 plugin、cross-project/copy identity semantics、Undo/History が historical manifest を選ぶ仕組みは本 slice に含めない。
- 本 spec は Issue #128 全体の製品受入を主張しない。headless mock port/store の restore admission sliceを対象とする。
