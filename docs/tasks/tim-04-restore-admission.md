---
id: "TASK-Tim04RestoreAdmission01"
type: "task"
status: "approved"
title: "TIM-04 restore admission tasks"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 restore admission tasks

## P0 — blocking

### T1 — restore API と typed surface を追加する

- Origin: Issue #128 / restore admission slice
- Summary: `restore_with_policy`、Standard 委譲、`NeedsRebind` outcome、Strict admission errorを追加する
- Acceptance criteria: 既存 `restore` caller を変更せずコンパイルでき、identity rejection と Strict rejectionが型で区別できる
- Depends on: なし
- Parallelizable: No
- Size: M
- Verify: `mise run check synvelis-project`
- Proof/review gates: 既存 public API の non-regression
- Files: `crates/synvelis-project/src/plugin_state.rs`

### T2 — identity admission を authoritative に実装する

- Origin: Issue #128 / stable authored identity validation
- Summary: captured binding を project binding と live port describe に照合し、volatile field を比較対象から外す
- Acceptance criteria: mismatch record では blob read と `port.restore` が行われず、対応する rebind reason が返る
- Depends on: T1
- Parallelizable: No
- Size: M
- Verify: `mise run test synvelis-project --test plugin_state`
- Proof/review gates: rebind oracle
- Files: `crates/synvelis-project/src/plugin_state.rs`、`crates/synvelis-project/tests/plugin_state.rs`

### T3 — Strict whole-manifest preflight を実装する

- Origin: Issue #128 / Strict exact restore gate
- Summary: quality、coverage、duplicate/count inconsistency、identity failure を1件の restore hook callより前に検出する
- Acceptance criteria: rejection 時に `RestoreAdmissionRejected` が返り、mock `restore` 呼出しが 0 件である
- Depends on: T2
- Parallelizable: No
- Size: M
- Verify: `mise run test synvelis-project --test plugin_state`
- Proof/review gates: partial mutation 非発生
- Files: `crates/synvelis-project/src/plugin_state.rs`、`crates/synvelis-project/tests/plugin_state.rs`

### T4 — canonical verification と evidence を整備する

- Origin: POLICIES / slice verification contract
- Summary: canonical mise lane を実行し、Pass/Fail/NotRun/Unsupported と環境失敗を evidence へ記録する
- Acceptance criteria: 未実行を Pass と記録せず、直接コマンドは補助証拠と区別する
- Depends on: T3
- Parallelizable: No
- Size: M
- Verify: task spec の canonical lane
- Proof/review gates: evidence JSONL/markdown の整合
- Files: `evidence/sv128/tim04-restore-admission.md`、`evidence/sv128/tim04-restore-admission.jsonl`

## P1 — non-blocking follow-up

### T5 — composition-root exposure

- Origin: 本 slice 後の残件
- Summary: Strict restore policy を production composition-root から選択可能にする
- Acceptance criteria: 本 slice では未実装。後続の app/registry/discovery owner laneで扱う
- Depends on: T4
- Parallelizable: Yes
- Size: M
- Verify: 後続 lane の製品検証
- Proof/review gates: app integration evidence
- Files: 後続 task で確定
