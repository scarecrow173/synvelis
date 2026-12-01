---
id: "IMPL-TiM01pPqNiNpUt00000006"
type: "impl"
status: "in-progress"
title: "TIM-01 任意 PPQN 入力の実装記録"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/125"]
  implements: ["docs/tasks/tim-01-ppqn-input.md"]
  depends-on: ["docs/test-specs/tim-01-ppqn-input.md"]
  references: ["evidence/sv125/tim01-ppqn-input-headless.md"]
  changes:
    modified:
      - {type: "file", path: "crates/synvelis-app/src/screens.rs"}
      - {type: "file", path: "crates/synvelis-app/src/ui_ops.rs"}
      - {type: "file", path: "crates/synvelis-app/tests/tim01_ppqn_widget.rs"}
metadata:
  experiments:
    adopted: []
    rejected: []
---

# TIM-01 任意 PPQN 入力の実装記録

## Summary

Project タブの任意 PPQN 入力を headless の選択・プレビュー経路に追加した。

## Context

既存のボタンは `new_ppqn` を固定値として宣言するため、推奨値以外は入力できなかった。[実装タスク](../tasks/tim-01-ppqn-input.md)では、既存のプレビュー経路を残したまま任意入力を追加する。

## Implementation

`screens.rs` の `ppqn.candidates` に二つの `InputSpec` を追加した。`ui_ops.rs` の `op_project_ppqn` は入力 Action を既存の選択・プレビューと同じ処理に合流させ、入力 Action に明示されたポリシー以外を受け付けない。

## Related Experiments

なし。

## Validation

`tim01_ppqn_widget.rs` は `submit_input` のコマンド ID でレシートを照合し、確定・取消の結果を再投影した spec で確認する。実行結果は [headless 証跡](../../evidence/sv125/tim01-ppqn-input-headless.md)を参照。

## Risks

headless fixture は GPUI の描画と、実 OS のフォーカスや IME による入力を検証しない。受入行 1–3 は本スライスでは再認定しない。

## Follow-ups

行 4 の実 Window・画素・フォーカス・IME・実 OS 操作は `ruviform#1112` の後に別途検証する。
