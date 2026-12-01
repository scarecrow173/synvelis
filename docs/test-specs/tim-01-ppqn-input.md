---
id: "TSPEC-TiM01pPqNiNpUt00000003"
type: "test-spec"
status: "approved"
title: "TIM-01 任意 PPQN 入力の headless 検証"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/125"]
  verifies: ["docs/specs/tim-01-ppqn-input.md"]
  derives-from: ["docs/designs/tim-01-ppqn-input.md"]
  implemented-by: ["crates/synvelis-app/tests/tim01_ppqn_widget.rs"]
---

# TIM-01 任意 PPQN 入力のテスト仕様

OS-L1（Required）の fixture は本番の `ViewHost` と `NativeShell` を FakeDriver に接続する。`mise run test synvelis-app --test tim01_ppqn_widget` で入力からコマンド結果と spec 再投影までを確認する。

| ケース | 判定 |
| --- | --- |
| 入力 spec | 推奨値と同じパネルに二つの整数入力、上下限を含む |
| `exact` | 空白付き `2400` と境界値 `1` / `32767` を受理し、確定前後で Project PPQN の表示を区別する |
| `round/nearest_even` | 奇数 tick のプロジェクトで `2400` の `exact` はプレビュー不適用、`round` は適用可能、取消しても Project PPQN は不変 |
| 不正文字列 | 範囲外・非整数で `InvalidInput`、Action なし |
| 偽造 Action | 範囲外・型違反・必須値欠落・ポリシー上書き・未知 Action を拒否し、候補を残さない |
| 推奨値ボタン | 既存 fixture の選択・確定・取消、厳密変換拒否を維持 |

GUI-L2 は Deferred / NotRun。GPUI-simulated scenario は入力の描画や実 OS 操作を証明しない。
