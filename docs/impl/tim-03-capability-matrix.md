---
id: "IMPL-tim03Capability127"
type: "impl"
status: "approved"
title: "TIM-03 Capability Matrix"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 Capability Matrix — 実装

- Player の `process_boundary.rs` に計測セル、provenance、精度導出を追加した。`host.rs` の adapter と `lib.rs` の export を通じ、既存の構成 API から利用できる。
- App の standalone integration test は共有 staging helper を再利用する。新 helper はハッシュ、観測値、証跡を扱い、テストは本番 project/control/runner 経路を使う。
- `mise.toml` に runner build を含む正規入口を追加した。`Cargo.toml`、`Cargo.lock`、Ruviform pin、既存の composition、検証 lane は変更していない。
- [検証](../../evidence/sv127/tim03-capability-matrix/verification.md) はローカルの記録であり、Issue 全体や製品受入の判定ではない。RF `#628` 固定 oracle の統合条件は [設計](../designs/tim-03-capability-matrix.md) に記載する。
