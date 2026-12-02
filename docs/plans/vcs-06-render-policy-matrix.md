---
id: "PLAN-Vcs06RenderPolicyMatrix01"
type: "plan"
status: "approved"
title: "VCS-06 render_policy matrix implementation plan"
created: "2026-12-03"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/97"
    - "docs/designs/vcs-06-render-policy-matrix.md"
  derives-from:
    - "docs/designs/vcs-06-render-policy-matrix.md"
---

# VCS-06 render_policy matrix implementation plan

## Why this plan exists

schema v15 の `render_policy` は永続化済みだが、VCS-06 ledger に coverage evidence がない。本 plan は src implementation に踏み込まず、現行挙動を再現可能な fixture と evidence へ落とす順序を決める。

## Approach

1. `ProjectMetaAdapter`、snapshot capture、restore-as-copy、apply singleton gate、merge render-policy guard、既存 `vcs06_*` matrix を読み、観測点を確定する。
2. `vcs06_render_policy_matrix.rs` を追加し、diff gap、AA fast path、restore verbatim、apply fail-closed rejection を pin する。
3. targeted test で fixture を確認し、観測が設計と違えば ledger verdict を実測に合わせる。
4. discovery、spec/design/plan/task/test-spec/impl ir/impl exp を lease 内へ作る。
5. ledger の Case 行、環境、fixture index を schema v16/policy v4/schema v15 `render_policy` に同期する。
6. canonical mise lane を実行し、`evidence/sv97/` に machine-readable row と日本語 summary を記録する。
7. lease 内 diff を確認し、branch push と PR 作成へ進む。

## Task breakdown

| # | Task | Depends on | Parallelizable |
| --- | --- | --- | --- |
| T1 | 現行実装と既存 matrix の調査 | なし | No |
| T2 | render_policy fixture tests | T1 | No |
| T3 | discovery と docs chain | T2 | No |
| T4 | ledger evidence 更新 | T2 | No |
| T5 | canonical verification と evidence | T3, T4 | No |
| T6 | branch/PR 仕上げ | T5 | No |

## Proof obligations

- render-policy-only pair では digest が異なり、render_policy を除いた projection が一致することを示す。
- AB/BA の zero-change `Equal`/`Complete` を AA fast path と区別する。
- restore envelope readback で opaque JSON と独立 project identity を確認する。
- apply は synthetic evidence による rejection 観測であり、capability 実装と区別する。
- 実行した検証だけを Pass とし、NotRun/Unsupported/Blocked を昇格しない。

## Verification targets

canonical lane は `mise run fmt-check`、`mise run check synvelis-project`、`mise run lint synvelis-project`、`mise run test synvelis-project`、`mise run test-rt` とする。targeted test や direct cargo は補助証拠と明記する。`*-full`、MSRV、3OS、real GUI/plugin/render/provider/consumer lane は本 slice の必須検証に含めない。
