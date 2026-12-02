---
id: "PLAN-Cb06StripRenderCache01"
type: "plan"
status: "approved"
title: "CB-06 Strip render cache identity — implementation plan"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/283"
---

# CB-06 Strip render cache identity — implementation plan

1. 最新 `origin/main` から `feature/283-strip-render-cache` を起こし、前提 PR #447/#547/#549/#551 の merge commit が ancestry に入っていることを確認する。
2. `StripFieldsAdapter`、`scope_objects`、`resolve_render_project`、`resolve_recipe`、invalidation、artifact publish/lookup の責務境界を診断する。
3. `crates/synvelis-render/tests/cb06_strip_render.rs` に strip fixture を作り、track strip、return bus、send、master route、sidechain key feed を実 project op で構成する。
4. branch pin 再検証、candidate/live 分離、typed boundary inventory、verified artifact reuse/stale、temporal invalidation、shared sidechain upstream propagation の 6 invariant を test で固定する。
5. test が現行実装の失敗を示した場合のみ責務層で最小修正する。全 invariant が Pass した場合は production source を変更しない。
6. canonical mise lane、headless dependency contract、prek を実行し、Pass/Fail/NotRun/Unsupported を evidence に記録する。
7. docs index は編集せず、Coordinator が統合時に整備する旨を PR に書く。
