---
id: "PLAN-TiM01pPqNiNpUt00000004"
type: "plan"
status: "approved"
title: "TIM-01 任意 PPQN 入力の実施計画"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/125"]
  implements: ["docs/specs/tim-01-ppqn-input.md", "docs/designs/tim-01-ppqn-input.md"]
  implemented-by: ["docs/tasks/tim-01-ppqn-input.md"]
---

# TIM-01 任意 PPQN 入力の実施計画

[任意 PPQN 入力の仕様](../specs/tim-01-ppqn-input.md)と[プレビューの接続設計](../designs/tim-01-ppqn-input.md)を、次の順に実装する。

1. Project タブに二つの整数 `InputSpec` を投影し、既存 op の選択・プレビュー処理へ接続する。
2. 既存の mounted fixture で入力境界、op 境界、レシート、確定・取消後の表示を確認する。
3. `synvelis-app`、RT、native、GPUI-simulated、MSRV の指定 mise レーンを実行し、[証跡](../../evidence/sv125/tim01-ppqn-input-headless.md)に結果を記録する。

実 GUI は `ruviform#1112` の Input renderer が入った後に、別の受入として検証する。
