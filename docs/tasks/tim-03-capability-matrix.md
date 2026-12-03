---
id: "TASK-tim03Capability127"
type: "task"
status: "approved"
title: "TIM-03 Capability Matrix"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 Capability Matrix — 作業項目

- [x] Exact scope の台帳と measurement provenance を追加する。
- [x] 既存の宣言型へ変換する API を追加し、オフライン判定を headless test で検証できるようにする。
- [x] CLAP/VST3 certification lane を追加し、証跡と非対象セルを JSONL に出力する。
- [x] RF `#628` 固定 PCM/Event oracle を test-only 依存として gain セルと instrument-timing セルに統合する。
- [ ] production scan/registry、複数イベント順、endpoint object detach receipt、note-off/release(rf `#1127` 未 pin)を別の検証契約として扱う。
- [ ] 対象 SHA の統合 CI と外部ゲートを確認する。docs index は Coordinator が統合時に整備する。

実行の判定は [verification](../../evidence/sv127/tim03-capability-matrix/verification.md) を参照する。
