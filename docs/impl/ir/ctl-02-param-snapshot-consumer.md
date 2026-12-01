---
id: "IMPL-68eV9kmY1rgu2Cc9VjFd3f"
type: "impl"
status: "in-progress"
title: "CTL-02 snapshot consumer 実装記録"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "docs/tasks/ctl-02-param-snapshot-consumer.md"
---

# CTL-02 snapshot consumer 実装記録

## 実装

`PluginHostProcessors` は公開済み接続から non-RT snapshot 口を提供する。production の factory/route 登録で `params` は bind の入力にしない。互換 API のフィールドは残すが、`Current` の取得に失敗した接続を旧カタログで補わない。

`ParamDispatch` が host status と token を保持し、plan に含まれる raw ID と既存の token を照合する。読み取り専用や未知 ID では session record を作らない。旧 token で既存 binding を更新しないため、同名の別 ID へ配信先を付け替えない。

## Verification

[証跡](../../../evidence/sv122/param-snapshot-consumer-verification.md)を参照。ローカル検証は変更範囲を対象とし、統合検証は merge 後の対象 main SHA で必要 CI が終了してから判定する。docs index は Coordinator が統合時に整備する。

## 残件

post-attachment mutation、parameter notice からの自動同期、CLAP の再 activation、PCM negative matrix は別途検証する。GUI・2Window、実 Realtime/Offline parity、AudioLens、独立 oracle、3OS はこの変更によって受入済みとはならない。
