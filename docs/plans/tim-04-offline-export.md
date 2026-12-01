---
id: "PLAN-Tim04OfflineExport01"
type: "plan"
status: "approved"
title: "TIM-04 offline export decode budget plan"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
---

# TIM-04 offline export decode budget plan

1. AC1: `export.rs` で接続済み instance から graph latency を予測し、decode 後に compile 結果と照合する。
2. `tim04_offline_export.rs` から public export を実行し、fixture 相当の遅延、並列合流、compile 不一致を検証する。
3. Windows の正規 mise lane の実行結果を [証跡](../../evidence/sv764/verification.md) に記録する。ローカル検証と merge 後の SHA に対する統合 CI は別に判定する。

後続は AC2 event plan、AC3 digest と attestation の照合境界、AC4 実 ABI の独立 PCM oracle の順で進める。AC3 の seam は本 slice で決定しない。docs index は Coordinator が統合時に整備する。
