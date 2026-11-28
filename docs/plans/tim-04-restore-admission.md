---
id: "PLAN-Tim04RestoreAdmission01"
type: "plan"
status: "approved"
title: "TIM-04 restore admission implementation plan"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 restore admission implementation plan

## Why this plan exists

TIM-04 では save 側の quality gate と persistence evidence は既に存在するが、restore 側は blob presence/digest の確認後に bytes を plugin へ渡していた。capture 時と別の plugin/version/capability へ rebind されていても、silent substitution を防ぐ境界がなかった。この plan は restore admission を `PluginStateSession` に閉じて実装し、headless 検証までを one slice で完了させる。

## Approach

1. `restore_with_policy(request, StateQualityPolicy)` を追加し、既存 `restore` を `Standard` への委譲に保つ。
2. identity mismatch を表す `NeedsRebind` outcome と reason enum を additive に追加する。
3. Captured record について、captured binding を project `ProcessorBinding::Resolved` と live `describe` の stable identityへ照合する。
4. `Strict` では per-record restore の前に manifest 全体を preflight し、quality、coverage、duplicate/count inconsistency、identity rejection を typed session error にする。
5. mock port/store による rebind oracle、identity mismatch matrix、volatile identity non-invalidation、既存 restore 非回帰を追加する。
6. canonical mise lane を実行し、結果と環境失敗を evidence に記録する。

## Task breakdown

| # | Task | Depends on | Parallelizable |
|---|---|---|---|
| T1 | API/outcome/error types と restore policy 分岐 | なし | No |
| T2 | identity admission helper | T1 | No |
| T3 | Strict whole-manifest preflight | T2 | No |
| T4 | mock fixture の project-derived binding 化と新規 tests | T3 | No |
| T5 | canonical verification と evidence | T4 | No |

## Proof obligations

- 破壊的変更をしない: 既存 `restore` の signature、Standard conditional restore、manifest/project schema を維持する。
- 前進: Strict の admission rejection では `PluginStatePort::restore` が 0 件であることを mock call log で示す。
- 正しい失敗: missing binding、removed processor、unresolved binding、absent live binding、stable identity mismatch を typed outcome/error で区別する。
- runtime volatility の扱い: `host_runtime_instance` と `graph_generation` の差だけでは通常 reload を拒否しない。

## Verification targets

canonical lane は `mise run fmt-check`、`mise run check synvelis-project`、`mise run lint synvelis-project`、`mise run test synvelis-project --test plugin_state`、`mise run test synvelis-project`、`mise run check synvelis-player`、`mise run lint synvelis-player`、`mise run test synvelis-player --test tim04_plugin_state`、`mise run test-rt`、`mise run check-headless-deps` とする。real ABI/L1 lane は artifact-dependent であり、本 slice の受入には使わない。
