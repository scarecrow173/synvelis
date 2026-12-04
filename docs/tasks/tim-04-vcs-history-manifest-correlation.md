---
id: "TASK-Tim04VcsHistoryManifestCorrelation01"
type: "task"
status: "approved"
title: "TIM-04 VCS history manifest correlation tasks"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 VCS history manifest correlation tasks

## P0 — blocking

### T1 — docs chain を確定する

- Summary: correlation key、VCS project_head semantics、migrated/legacy snapshot、failure policy、non-goalsを spec/design/plan/tasks/test-specに記録する
- Acceptance criteria: 6文書が同じ semantic boundaryを持ち、docs indexを更新しない
- Depends on: なし
- Verify: 文書レビュー
- Files: `docs/specs/tim-04-vcs-history-manifest-correlation.md`、`docs/designs/tim-04-vcs-history-manifest-correlation.md`、`docs/plans/tim-04-vcs-history-manifest-correlation.md`、`docs/tasks/tim-04-vcs-history-manifest-correlation.md`、`docs/test-specs/tim-04-vcs-history-manifest-correlation.md`、`docs/impl/ir/tim-04-vcs-history-manifest-correlation.md`

### T2 — resolver metadataを保持する

- Summary: `SnapshotEnvelope.revision`を source bytes metadataとして immutable snapshotに保持し、resolver経由でない VCS snapshotとの区別を可能にする
- Acceptance criteria: Live/VCS/migrated snapshotで source revisionを観測でき、public struct literal compatibilityを壊さない
- Depends on: T1
- Verify: `mise run test synvelis-project --test vcs01_snapshot`
- Files: `crates/synvelis-project/src/snapshot/types.rs`、`crates/synvelis-project/src/snapshot/mod.rs`、`crates/synvelis-project/tests/vcs01_snapshot.rs`

### T3 — VCS correlationを restore-as-copyへ接続する

- Summary: VCS copy envelope revisionと plugin-state selectionを source bytes revisionから導き、unsupported pinを解除する
- Acceptance criteria: committed/staged positive copyが一意な historical manifestを選び、選択できない場合は typed failureで publishしない
- Depends on: T2
- Verify: `mise run test synvelis-project --test tim04_vcs_history_manifest_correlation`
- Files: `crates/synvelis-project/src/restore/mod.rs`、`crates/synvelis-project/tests/tim04_vcs_history_manifest_correlation.rs`

### T4 — restore matrix非回帰と intentional behavior changeを固定する

- Summary: `vcs06_restore_matrix` の unsupported pinを更新し、Live/Saved/Recovery copy restore、plugin instance identity、plugin_state seamの非回帰を確認する
- Acceptance criteria: focused matrixが passし、pin変更理由が evidence/PRに記録される
- Depends on: T3
- Verify: `mise run test synvelis-project --test vcs06_restore_matrix`、`mise run test synvelis-project --test vcs06_plugin_instance_matrix`、`mise run test synvelis-project --test plugin_state`
- Files: `crates/synvelis-project/tests/vcs06_restore_matrix.rs`、`crates/synvelis-project/tests/vcs06_plugin_instance_matrix.rs`、`crates/synvelis-project/tests/plugin_state.rs`

### T5 — canonical verification/evidence/PRを完了する

- Summary: canonical mise laneを実行し、evidence markdown/JSONLとPR本文へ結果を記録する
- Acceptance criteria: 未実行を Passと書かず、InfrastructureFailureを分類し、ローカル検証と統合検証を区別する
- Depends on: T4
- Verify: task spec canonical lane
- Files: `evidence/sv128/tim04-vcs-history-manifest-correlation.md`、`evidence/sv128/tim04_vcs_history_manifest_correlation.jsonl`

## P1 — non-blocking follow-up

### T6 — production integration

- Summary: production Undo/History UI、composition-root wiring、destination plugin rebind/restore execution、real ABI/offline render、GUIを後続 laneで扱う
- Acceptance criteria: 本 sliceでは実装しない。製品 gate evidenceは後続で作る
- Depends on: T5
- Parallelizable: Yes
