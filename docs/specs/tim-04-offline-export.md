---
id: "SPEC-Tim04OfflineExport01"
type: "spec"
status: "approved"
title: "TIM-04 offline export decode budget"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/764"
---

# TIM-04 offline export decode budget

Issue #764 の AC1 は、offline export が chain processor の遅延を含む範囲を decode し、compile、render、検証、publish まで完了できることを求める。decode 範囲は `[max(0, start - preroll), end + tail + graph_latency)` とする。書き出す範囲 `[start, end + tail)` は変わらない。

遅延は接続済みの processor instance が報告する `GraphProcessor::latency()` を使う。直列経路では加算し、合流点では上流の最大値を選ぶ。compile 後の `PreparedRender::total_latency()` が最終判定の正本であり、予測値と違えば処理を停止する。`OnePole` の遅延は含めるが、`Delay` は tail を持つ effect であり PDC 遅延には含めない。

host 不在の chain processor は `PluginUnavailable`、`Verified` でない instance は `OfflineCapabilityMismatch` のまま拒否する。既存の scoped attestation の意味は変更しない。event plan install (AC2)、実行直前の digest・scope・provenance 照合 (AC3)、実 VST3/CLAP の full export (AC4) は後続とする。
