---
id: "IMPL-Tim04OfflineExport01"
type: "impl"
status: "approved"
title: "TIM-04 offline export decode budget implementation record"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
---

# TIM-04 offline export decode budget implementation record

`crates/synvelis-render/src/export.rs` は、接続済み processor を検証済み graph の順で参照し、audio path の最大累積遅延を decode budget に加える。decode 済み clip renderer と同じ factory に processor を渡し、compile 後の遅延が予測と異なる場合は出力を開始しない。

`crates/synvelis-render/tests/tim04_offline_export.rs` は WAV readback の PCM oracle と frame count で公開 API を検証し、遅延不一致では Compile failure と destination 不在を確認する。実行結果は [検証記録](../../../evidence/sv764/verification.md) を参照。

AC2/AC3/AC4、host seam、基盤 pin、専用 lane は変更していない。sv128 の direct `PreparedRender` 証跡は本 slice の full export 証跡とは別に扱う。docs index と merge 後の統合 CI 確認は Coordinator が担当する。
