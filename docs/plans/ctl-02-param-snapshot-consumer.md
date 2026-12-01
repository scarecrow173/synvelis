---
id: "PLAN-2hMg9dE1uJBkP7xWcNsRyF"
type: "plan"
status: "in-progress"
title: "CTL-02 snapshot consumer 移行手順"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "docs/designs/ctl-02-param-snapshot-consumer.md"
---

# CTL-02 snapshot consumer 移行手順

1. `host.rs` と `routing_engine.rs` で公開済み接続の非 RT snapshot 照会口を渡す。`composition.rs` の静的カタログ登録を外す。
2. `binding.rs`・`dispatch.rs`・`routing_control.rs` で status、token、stamped install を接続する。静的経路は互換用として分離する。
3. PC-C4 L1 の `test_gain` で列挙、拒否、同じ raw ID を持つ別インスタンスへの非配信、現行 token の配信を検証する。`test_dynamic_params` は初期パラメータと、実行可能な場合の同一レイアウト再走査だけを検証する。
4. Windows で対象 package と ABI lane を実行し、[証跡](../../evidence/sv122/param-snapshot-consumer-verification.md)に検証範囲を記録する。

最大のリスクは、世代切替時に古いイベントを新世代の token で再計画することである。再計画では元の token を保持し、現在の authority と照合する。永続データ形式は変えないため、ロールバックはコード差分の revert で行える。旧 pin への切替や UI vendor の更新を含めない。
