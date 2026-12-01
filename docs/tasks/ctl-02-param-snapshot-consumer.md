---
id: "TASK-6Le44jpV85tEvjtTcXxGDB"
type: "task"
status: "in-progress"
title: "CTL-02 snapshot consumer 基盤の実装と検証"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "docs/plans/ctl-02-param-snapshot-consumer.md"
  verified-by:
    - "docs/test-specs/ctl-02-param-snapshot-consumer.md"
---

# CTL-02 snapshot consumer 基盤の実装と検証

## 完了条件

- production composition から静的テーブルを正本とする経路を外し、公開済み接続の host status で bind・install を検証する。
- 両 ABI の正例・負例を `mise run test-pc-c4-l1` で実行し、exit code と観測を保存する。現行 lifecycle が提供しない動作を Pass としない。
- `synvelis-player`・`synvelis-app` の canonical check/lint/test と TIM-03・RT の結果を証跡へ記録する。`Cargo.lock`、UI vendor、docs index は変更しない。
