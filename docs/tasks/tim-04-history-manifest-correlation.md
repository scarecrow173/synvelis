---
id: "TASK-Tim04HistoryManifestCorrelation01"
type: "task"
status: "approved"
title: "TIM-04 history manifest correlation tasks"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 history manifest correlation tasks

## P0 — blocking

### T1 — docs chain を確定する

- Origin: Issue #128 / TIM-04 history manifest correlation slice
- Summary: correlation key、locator 別 policy、additive seam、failure policy、非対象を spec/design/plan/tasks/test-spec に記録する
- Acceptance criteria: 6 文書が同じ semantic boundary を持ち、docs index を更新しない
- Depends on: なし
- Parallelizable: No
- Size: M
- Verify: 文書レビュー
- Proof/review gates: implementation と evidence が同じ語彙を使う
- Files: `docs/specs/tim-04-history-manifest-correlation.md`、`docs/designs/tim-04-history-manifest-correlation.md`、`docs/plans/tim-04-history-manifest-correlation.md`、`docs/tasks/tim-04-history-manifest-correlation.md`、`docs/test-specs/tim-04-history-manifest-correlation.md`、`docs/impl/ir/tim-04-history-manifest-correlation.md`

### T2 — immutable manifest enumeration seam を追加する

- Origin: design T2
- Summary: `PluginStateStore::manifest_names`、directory/in-memory override、`RestorePluginStateSource` の additive read seamを追加する
- Acceptance criteria: 既存 HEAD-only implementorがコンパイルでき、real in-memory/directory storeが複数 manifest を列挙できる
- Depends on: T1
- Parallelizable: No
- Size: M
- Verify: `mise run test synvelis-project --test plugin_state`
- Proof/review gates: mutable HEAD観測と immutable object enumerationを混同しない
- Files: `crates/synvelis-project/src/plugin_state.rs`、`crates/synvelis-project/src/restore/mod.rs`、`crates/synvelis-project/src/lib.rs`、`crates/synvelis-project/tests/plugin_state.rs`

### T3 — historical manifest selection を restore-as-copy に接続する

- Origin: design selection algorithm
- Summary: locator から correlation keyを導き、candidate validationと一意選択を行い、preflight/materialize で使う
- Acceptance criteria: HEADが進んだ後に古い snapshot を copy すると古い manifest が選ばれ、no-match/ambiguous/unsupported/corrupt candidate が成功にならない
- Depends on: T2
- Parallelizable: No
- Size: L
- Verify: `mise run test synvelis-project --test vcs06_restore_matrix`
- Proof/review gates: source HEAD unchanged、verbatim manifest/blob copy
- Files: `crates/synvelis-project/src/restore/mod.rs`、`crates/synvelis-project/tests/vcs06_restore_matrix.rs`

### T4 — plugin instance matrix と package non-regression を確認する

- Origin: slice acceptance 6/7/8
- Summary: plugin instance identity preservation を変えず、strict restore admission と existing Standard restore semantics の非回帰を確認する
- Acceptance criteria: `vcs06_plugin_instance_matrix` と focused `plugin_state` suiteが pass し、stable identity semantics を弱めない
- Depends on: T3
- Parallelizable: No
- Size: M
- Verify: `mise run test synvelis-project --test vcs06_plugin_instance_matrix`、`mise run test synvelis-project --test plugin_state`
- Proof/review gates: PR #711 stable identity boundary
- Files: `crates/synvelis-project/tests/vcs06_plugin_instance_matrix.rs`、`crates/synvelis-project/tests/plugin_state.rs`

### T5 — canonical verification/evidence/PR を完了する

- Origin: POLICIES / worker contract
- Summary: canonical mise lane を実行し、evidence markdown/JSONL と PR本文へ結果を記録する
- Acceptance criteria: 実行していない検証を Pass と書かず、InfrastructureFailure を分類し、ローカル検証と統合検証を区別する
- Depends on: T4
- Parallelizable: No
- Size: M
- Verify: task spec canonical lane
- Proof/review gates: evidence と実測の一致
- Files: `evidence/sv128/tim04-history-manifest-correlation.md`、`evidence/sv128/tim04_history_manifest_correlation.jsonl`

## P1 — non-blocking follow-up

### T6 — production Undo/History integration

- Origin: 本 slice 後の残件
- Summary: production Undo/History UI と composition-root から historical restore/copy policy を利用可能にする
- Acceptance criteria: 本 slice では実装しない。後続 lane で app/UI wiring と product evidence を作る
- Depends on: T5
- Parallelizable: Yes
- Size: L
- Verify: 後続 lane の製品検証
- Proof/review gates: app integration evidence
- Files: 後続 task で確定
