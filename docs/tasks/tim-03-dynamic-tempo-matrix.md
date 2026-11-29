---
id: "TASK-tm03Ta127DynMatrix"
type: "task"
status: "approved"
title: "TIM-03 dynamic tempo edit matrix"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  references: ["docs/plans/tim-03-dynamic-tempo-matrix.md"]
  verified-by: ["docs/test-specs/tim-03-dynamic-tempo-matrix.md"]
---

# TIM-03 dynamic tempo edit matrix タスク

slice: `tim03-dynamic-tempo-edit-matrix-headless-s1`。production code は変更せず、headless finite matrix、machine-readable evidence、文書を追加する。docs index は変更しない。

## Verification

canonical は `mise run fmt-check`、`mise run check synvelis-player`、`mise run lint synvelis-player`、`mise run test synvelis-player`、`mise run test-rt`、`mise run check-headless-deps`、`mise exec -- prek run --all-files`。`mise exec -- cargo test --locked -p synvelis-player --test tim03_dynamic_tempo_matrix -- --nocapture --test-threads=1` は JSONL 抽出の補助証拠とする。結果は[検証記録](../../evidence/sv127/dynamic-tempo-matrix-verification.md)に集約する。
