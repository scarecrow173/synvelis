---
id: "TASK-Tim04OfflineExport01"
type: "task"
status: "approved"
title: "TIM-04 offline export decode budget tasks"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
---

# TIM-04 offline export decode budget tasks

- [x] AC1: 接続済み chain processor を含めて decode budget を計算し、compile 後に照合する。
- [x] headless export で単一経路、並列経路と直列 insert、予測不一致を検証する test を追加する。
- [ ] AC2: event plan を install し、frames 137、2048、5000 の変更を検証する。
- [ ] AC3: 実行直前の digest・scope・provenance を照合し、差替えを拒否する。
- [ ] AC4: 実 ABI の VST3 と CLAP で full export の PCM を独立 oracle と比較する。
- [ ] docs index を同期する（Coordinator が統合時に担当）。

ローカル検証結果は [検証記録](../../evidence/sv764/verification.md) を参照。AC1 は Issue 全体や製品最終受入の完了を意味しない。
