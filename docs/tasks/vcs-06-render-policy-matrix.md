---
id: "TASK-Vcs06RenderPolicyMatrix01"
type: "task"
status: "approved"
title: "VCS-06 render_policy matrix tasks"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "docs/plans/vcs-06-render-policy-matrix.md"
  derives-from:
    - "docs/plans/vcs-06-render-policy-matrix.md"
---

# VCS-06 render_policy matrix tasks

## P0 — blocking

### T1 — 現行境界を調査する

- Origin: Issue #97 / render_policy fixture matrix slice
- Summary: `ProjectMetaAdapter`、snapshot serialization、restore-as-copy、apply singleton gate、merge guard、既存 `vcs06_*` matrix を読み、観測点を確定する
- Acceptance criteria: gap の原因境界と downstream compensation を discovery に書ける
- Depends on: なし
- Parallelizable: No
- Size: S
- Verify: source inspection
- Proof/review gates: src 非変更
- Files: 読取のみ

### T2 — render_policy fixture matrix を追加する

- Origin: Issue #97 / VCS-DIFF-12・VCS-RESTORE-11・VCS-APPLY-11
- Summary: nested opaque JSON fixture で diff gap、AA fast path、restore verbatim、apply fail-closed rejection を pin する
- Acceptance criteria: `vcs06_render_policy_matrix.rs` の 4 tests が Pass し、観測が設計どおり記録できる
- Depends on: T1
- Parallelizable: No
- Size: M
- Verify: `mise run test synvelis-project --test vcs06_render_policy_matrix`（補助 targeted run）、最終的には `mise run test synvelis-project`
- Proof/review gates: `src/` 非変更、capability を Pass にしない
- Files: `crates/synvelis-project/tests/vcs06_render_policy_matrix.rs`

### T3 — discovery と docs chain を作成する

- Origin: slice documentation contract
- Summary: gap の症状、原因境界、merge compensation、apply/restore 境界、後続実装要件を日本語で自己完結に記録する
- Acceptance criteria: discovery と spec/design/plan/task/test-spec/impl ir/impl exp が lease 内にあり、test/evidence-only であることを明示する
- Depends on: T2
- Parallelizable: No
- Size: M
- Verify: docs review
- Proof/review gates: docs index 非変更
- Files: `docs/discovery/render-policy-vcs-diff-gap.md`、`docs/specs/vcs-06-render-policy-matrix.md`、`docs/designs/vcs-06-render-policy-matrix.md`、`docs/plans/vcs-06-render-policy-matrix.md`、`docs/tasks/vcs-06-render-policy-matrix.md`、`docs/test-specs/vcs-06-render-policy-matrix.md`、`docs/impl/ir/vcs-06-render-policy-matrix.md`、`docs/impl/exp/vcs-06-render-policy-matrix.md`

### T4 — ledger を更新する

- Origin: Issue #97 evidence ledger
- Summary: VCS-DIFF-12、VCS-RESTORE-11、VCS-APPLY-11 の行を追加し、環境と fixture index を schema v16/policy v4/schema v15 render_policy に同期する
- Acceptance criteria: diff=`Blocked`、restore=実測 verdict、apply=`Unsupported` で、headless Pass を capability Pass に昇格していない
- Depends on: T2
- Parallelizable: No
- Size: M
- Verify: ledger review
- Proof/review gates: verdict vocabulary
- Files: `evidence/reports/vcs-06-fixture-matrix-ledger.md`

### T5 — canonical verification と evidence を作成する

- Origin: POLICIES / slice verification contract
- Summary: 指定 5 つの mise 検証を実行し、結果を `evidence/sv97/` の JSONL row と日本語 summary に記録する
- Acceptance criteria: 実行コマンド、OS、exit code、結果、対象 SHA、Ruviform SHA、NotRun/Unsupported/Blocked を記録する
- Depends on: T3, T4
- Parallelizable: No
- Size: M
- Verify: canonical lane
- Proof/review gates: 実行していない検証を Pass にしない
- Files: `evidence/sv97/vcs-06-render-policy-matrix-verification.md`、`evidence/sv97/vcs-06-render-policy-matrix-verification.jsonl`

## P1 — non-blocking follow-up

### T6 — VCS-02 implementation owner が compare coverage を設計する

- Origin: 本 slice 後の残件
- Summary: `render_policy` の opaque exact comparison、apply surface、policy version bump を設計・実装する
- Acceptance criteria: 本 slice では未実装。後続 Issue/owner で扱う
- Depends on: T5
- Parallelizable: Yes
- Size: M
- Verify: 後続 VCS-02 lane
- Proof/review gates: typed diff・apply capability・merge guard 整理
- Files: 後続 task で確定
