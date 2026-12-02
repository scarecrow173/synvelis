---
id: "TASK-Tim04OfflineExport01"
type: "task"
status: "approved"
title: "TIM-04 offline export decode budget and event program tasks"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
---

# TIM-04 offline export decode budget and event program tasks

- [x] AC1: 接続済み chain processor を含めて decode budget を計算し、compile 後に照合する。
- [x] headless export で単一経路、並列経路と直列 insert、予測不一致を検証する test を追加する。
- [x] AC2: node-scoped offline transport event program を install し、frames 137、2048、5000 の gain 変更を headless fixture で検証する。
- [x] program なしの従来挙動、invalid program、install failure、seek/play 不整合の fail-closed test を追加する。
- [x] AC3: 実行直前の digest・scope・provenance を照合し、差替えを拒否する。
- [x] AC4: 実 ABI の VST3 と CLAP で full export の PCM を独立 oracle と比較する。
- [ ] docs index を同期する（Coordinator が統合時に担当）。

ローカル検証結果は [検証記録](../../evidence/sv764/verification.md) を参照。AC3/AC4 は fixture scope で実施済みだが、48 kHz stereo・8192-frame block・lookahead 64・`test_stateful` L1 fixture を超える一般化、project automation compiler、app/UI wiring、市販 plugin、3OS 製品受入は主張しない。Issue 全体や製品最終受入の完了を意味しない。
