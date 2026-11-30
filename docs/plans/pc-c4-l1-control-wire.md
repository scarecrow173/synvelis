---
id: "PLAN-pcC4L1ControlWire01"
type: "plan"
status: "approved"
title: "PC-C4 L1 syn.control wire plan"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  references:
    - "evidence/sv101/pc-c4-l1-control-wire.jsonl"
---

# PC-C4 L1 `syn.control.*` wire plan

1. fast write を direct seam から `syn.control.fast_control` へ移す。
2. automation-plan overwrite を再現し、write 前 pump へ修正する。
3. `status` の実値 evidence と `observe` success/fail-closed を追加する。
4. ledger projection、wrong-target count、PCM oracle、generation replacement evidence を維持する。
5. evidence/docs chain を作成し、canonical 11 lane を実行する。
6. docs index は編集せず Coordinator 統合時整備に残す。
