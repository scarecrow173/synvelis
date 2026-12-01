---
id: "SPEC-TiM01pPqNiNpUt00000001"
type: "spec"
status: "approved"
lifecycle: "current"
title: "TIM-01 任意 PPQN 入力の headless 契約"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/125"]
---

# TIM-01 任意 PPQN 入力

Project タブの推奨値ボタンに加え、`1..=32767` の整数を候補として入力できる。厳密変換（`exact`）と最近接偶数丸め（`round/nearest_even`）は別々の入力として選ぶ。

有効な入力は候補のプレビューまでを実行し、適用可能なプレビューを明示的に確定したときだけ Project PPQN を変更する。取消は候補を破棄する。範囲外・整数として解釈できない入力からはコマンドを発行しない。入力コマンドに変換ポリシーの上書きは認めない。

対象は `synvelis#125` の受入行 4 の headless 部分のみ。Project/Workspace スキーマと時刻の正本は変更しない。実 Window・画素・フォーカス・IME・実 OS 操作は `ruviform#1112` の後に別途受け入れる。

既存の候補選択は [PPQN 選択仕様](tim-01-ppqn-widget.md)、追加の検証条件は [任意 PPQN 入力のテスト仕様](../test-specs/tim-01-ppqn-input.md)を参照。
