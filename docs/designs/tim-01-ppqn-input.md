---
id: "DESIGN-TiM01pPqNiNpUt00000002"
type: "design"
status: "approved"
lifecycle: "current"
title: "TIM-01 任意 PPQN 入力と既存プレビューの接続"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/125"]
  realizes: ["docs/specs/tim-01-ppqn-input.md"]
---

# TIM-01 任意 PPQN 入力の設計

`ppqn.candidates` に二つの整数 `InputSpec` を追加する。範囲は Project の `PPQN_MIN` / `PPQN_MAX` を参照する。`ViewHost::submit_input` は前後の空白を除いた文字列を整数として検証し、成功時だけ `view` 宛てに `{new_ppqn}` を持つ Action を発行する。

| Action | ポリシー |
| --- | --- |
| `ppqn.input_exact` | `exact` |
| `ppqn.input_round` | `round/nearest_even` |

既存の `ppqn.*` ルーティングが Action を `syn.project.ppqn` に転送する。op は入力 Action の追加パラメータを拒否し、型検査と `ppqn_select` の範囲検査を経て、推奨値と同じプレビューを返す。ポリシーは Action で決まり、別途保存しない。既存の確定時のリビジョン照合と取消も変更しない。

転送と確定の詳細は [PPQN 選択の設計](tim-01-ppqn-widget.md)を参照。
