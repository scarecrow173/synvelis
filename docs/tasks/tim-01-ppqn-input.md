---
id: "TASK-TiM01pPqNiNpUt00000005"
type: "task"
status: "approved"
title: "TIM-01 任意 PPQN 入力の実装タスク"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/125"]
  implements: ["docs/plans/tim-01-ppqn-input.md"]
  depends-on: ["docs/test-specs/tim-01-ppqn-input.md"]
  implemented-by: ["docs/impl/tim-01-ppqn-input.md"]
---

# TIM-01 任意 PPQN 入力の実装タスク

[実施計画](../plans/tim-01-ppqn-input.md)に従い、次のファイルを変更する。

- `screens.rs` で exact と round の入力を投影する。
- `ui_ops.rs` で実行時の整数値を検証し、既存の選択・プレビュー処理へ渡す。
- `tim01_ppqn_widget.rs` で `submit_input` と偽造 Action の両境界を検証し、推奨値の既存ケースを維持する。

ルーティング、共通 fixture、データスキーマ、SMF export division、Presentation Driver の時刻管理は変更しない。
