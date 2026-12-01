---
id: "IMPLIR-tim03Capability127"
type: "impl"
status: "approved"
title: "TIM-03 Capability Matrix"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 Capability Matrix — Implementation IR

| 入力 | 変換 | 観測点 |
| --- | --- | --- |
| 実 ABI artifact、runner、固定 PCM、プロジェクト上の automation | 既存の production composition と boundary `Unknown` で測定 | plugin 出力、parameter plan と dispatch |
| 独立オラクルに合格した観測と provenance | Exact-scope lookup → `BoundaryDeclaration::from_matrix` | 新規 attach の capability、runtime pin、適用 report |
| 未測定・不一致・失敗・非対応 | 精度を exact にしない | 型付き理由と JSONL の verdict |

手動 exact 宣言を再利用する案は、宣言が観測より先に決まるため退けた。既存構成の public field は変更しない。RF `#628` は locked API が提供する汎用 PCM/MIDI oracle と、今回の RF `#630` gain step を分けて記録した。依存・lock の追加は不要であり、Loop/Tempo、State/Fault の全受入、Windows GUI-L2/EXT-L3 と他 OS のゲートは残る。
