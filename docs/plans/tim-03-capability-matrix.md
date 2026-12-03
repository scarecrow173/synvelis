---
id: "PLAN-tim03Capability127"
type: "plan"
status: "approved"
title: "TIM-03 Capability Matrix"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 Capability Matrix — 実装計画

1. Player にセル、測定 provenance、精度導出を追加し、既存境界宣言へ非破壊で変換する。
2. 既存の artifact/runner staging helper と production composition を使い、CLAP/VST3 を新しい standalone lane で実測する。既存 TIM-03 lane に測定済みの宣言を後付けしない。
3. 実 ABI の観測結果と canonical コマンドの結果を [evidence](../../evidence/sv127/tim03-capability-matrix/verification.md) に記録する。統合の受入判定は main への統合後に対象 SHA の CI で行う。

未対応のセルを実行したように見せる endpoint 直呼び、固定 `TransportInfo` 注入、runner への値注入は採用しない。RF `#628` 固定 oracle 統合は test-only dev-dependency として実施し、gain セルの入力 provenance/比較と instrument-timing の固定 note-on 実測を同一 lane に収録した。note-off/release は rf `#1127` が pin に無いため対象外とする。scan/registry は後続に分ける。Windows GUI-L2/EXT-L3、macOS/Linux、AudioLens はこの計画のローカル判定に含めない。
