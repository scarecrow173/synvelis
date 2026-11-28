---
id: "TSPEC-Tim04RestoreAdmission01"
type: "test-spec"
status: "approved"
title: "TIM-04 restore admission test spec"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 restore admission test spec

## Purpose

restore admission が silent substitution を防ぎ、Strict restore が manifest 全体の rejection を plugin mutation の前に検出することを、headless mock port/store で検証する。real ABI fixture や外部 process に依存しない。

## Rules

- R1: Strict restore は BestEffort、Unsupported、Failed を `RestoreAdmissionRejected` の typed failure にし、`restore` 呼出しを 0 件にする。
- R2: live processor が manifest にない場合、duplicate processor record がある場合、record count または distinct processor count が live count と一致しない場合、Strict restore は typed failure とする。
- R3: duplicate record による count 偽装を区別する。live `{A,B}` に対して manifest `{A,A}` は count が一致しても `DuplicateProcessorRecord`、`MissingLiveCoverage`、`CoverageCountMismatch` を報告する。
- R4: Captured record の `descriptor`、`version`、`capability_revision` が project `ProcessorBinding::Resolved` と live `describe` の両方に一致する場合だけ blob bytes を plugin へ届ける。
- R5: missing captured binding、removed processor、unresolved project binding、absent live binding、descriptor/version/capability mismatch は `NeedsRebind` の対応 reason とし、その record に `port.restore` を呼ばない。
- R6: capture plugin A → same semantic processor を plugin B へ rebind → restore拒否・bytes未適用 → original binding へ戻すと Strict restore 可能、という rebind oracle を観測する。
- R7: `host_runtime_instance` と `graph_generation` の差だけでは Strict restore を拒否しない。
- R8: blob corruption、missing blob、store denial、Unsupported/NotCaptured、missing_states、Standard conditional restore の既存 typed behavior を identity admission 以外で変えない。

## Cases

`crates/synvelis-project/tests/plugin_state.rs` に次の観測点を持つ。

- quality 3種の Strict rejection と restore call 0件。
- missing coverage、duplicate-hidden coverage、count mismatch、partial mutation 非発生。
- exact identity と volatile runtime identity の Strict 成功。
- identity rejection 5種と3つの stable field mismatch。
- project binding だけを変更した mismatch。
- rebind oracle。
- 既存 restore roundtrip、corruption/missing blob、permission matrix、copy restore、HEAD/blob readback reconciliation の非回帰。

## Evidence schema

`evidence/sv128/tim04-restore-admission.jsonl` は JSONL とし、各行は `case`、`driver`、`verdict`、`detail`、`observed`、`environment` を持つ。`environment` には対象 SHA、OS/arch、toolchain、ruviform resolved rev、canonical か補助証拠かを記録する。artifact-dependent real ABI/L1 lane は本 slice の受入に使わず、実行しない場合は `NotRun` と理由を記録する。
