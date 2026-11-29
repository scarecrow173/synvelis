---
id: "PLAN-tm03Pl127DynMatrix"
type: "plan"
status: "approved"
title: "TIM-03 dynamic tempo edit matrix"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  references: ["docs/designs/tim-03-dynamic-tempo-matrix.md"]
---

# TIM-03 dynamic tempo edit matrix 実装計画

| 順序 | 対象 | 完了の根拠 |
| --- | --- | --- |
| 1 | 最新 `origin/main` と既存 TIM-03/undo-redo/musical transport 実装 | production refresh が event identity・snapshot identity・PPQN fail-closed を既に持つことを確認する。 |
| 2 | `crates/synvelis-player/tests/tim03_dynamic_tempo_matrix.rs` | finite matrix 46 行を fake plugin endpoint で実行し、wrong delivery 0・stale suppression・PPQN 分岐を確認する。 |
| 3 | `evidence/sv127/dynamic-tempo-matrix.jsonl` と raw log | targeted stdout から machine rows を抽出し、tested SHA・ verdict を照合する。 |
| 4 | canonical lane | `fmt-check`、check/lint/test player、test-rt、check-headless-deps、prek の結果を Pass/Fail/NotRun/InfrastructureFailure に分ける。 |
| 5 | docs と PR | 設計・仕様・計画・タスク・テスト仕様・実装記録・検証記録を日本語で残す。docs index は変更しない。 |

実装欠陥が見つかった場合のみ `musical_transport.rs`/`dispatch.rs`/`routing_control.rs` で最小修正する。lease 外が必要な場合は実装せず Coordinator に確認する。ruviform pin、`Cargo.toml`、`mise.toml` は変更しない。
