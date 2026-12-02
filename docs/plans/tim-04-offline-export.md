---
id: "PLAN-Tim04OfflineExport01"
type: "plan"
status: "approved"
title: "TIM-04 offline export decode budget and event program plan"
created: "2026-12-02"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
---

# TIM-04 offline export decode budget and event program plan

1. AC1: `export.rs` で接続済み instance から graph latency を予測し、decode 後に compile 結果と照合する。
2. AC2: `spec.rs` の `OfflineTransportEventProgram` で semantic chain processor と compiled `TransportPlan<EventKind>` を explicit input として受け取る。`export_with_host_and_event_programs` は frozen snapshot と render request だけを参照し、compile 後・render 開始前に既存 `PluginNodeControl` へ install/seek/play を stage する。
3. `tim04_offline_export.rs` で frames 137、2048、5000 の gain program、空 program の従来挙動、frame-base 不一致、control seam 不在、seek/play 不整合を headless fixture で検証する。
4. Windows の正規 mise lane の実行結果を [証跡](../../evidence/sv764/verification.md) に記録する。ローカル検証と merge 後の SHA に対する統合 CI は別に判定する。

後続は AC3 digest・scope・provenance 照合、AC4 実 ABI の独立 PCM oracle の順で進める。AC3 の seam は本 slice で決定しない。project automation compiler、app/UI wiring、ProcessorConnection/host seam 変更、real ABI lane は本 slice に含めない。docs index は Coordinator が統合時に整備する。
