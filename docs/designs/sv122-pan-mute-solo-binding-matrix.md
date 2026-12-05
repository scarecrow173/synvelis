---
id: "DESIGN-sv122ac1matrix0001"
type: "design"
status: "approved"
title: "sv122 AC1 Pan/Mute/Solo binding matrix 設計"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  implements:
    - "docs/specs/sv122-pan-mute-solo-binding-matrix.md"
  verified-by:
    - "docs/test-specs/sv122-pan-mute-solo-binding-matrix.md"
---

# sv122 AC1 Pan/Mute/Solo binding matrix 設計

## 配置

正本は `synvelis-project` の persisted control target、routing transaction、undo history に残す。app adapter は role+owner discovery、subscription reconciliation、projection translation だけを担い、canonical value の第二正本を持たない。

## narrow 判定

最新 main には次が既に吸収されていた。

- `five_role_endpoint_matrix_survives_history_and_reload`: 5 role の write/readback/undo/redo/save/reload。
- `pan_mute_solo_endpoint_authority_observation`: production op による Pan first explicit use。
- `mixer_adapter_discovers_pan_and_send_level_targets` と `mixer_strip_targets_resolve_by_role_and_owner`: driver-neutral row discovery。
- `five_role_matrix_keeps_one_target_identity_through_write_history_reload_and_automation`: project-core の automation/reload matrix。
- send create failure/rollback の project-core 非回帰。

この slice で残っていたのは、app endpoint projection が automation/base/evaluation source を区別して公開しないこと、app surface で automation lane identity/reload を pin していないこと、send atomicity を app endpoint undo 経路で pin していないことだった。

## projection 設計

`syn.control.projection` の parameter observed value は `base`、`automation`、`reference`、`reference_source` を `InspectorBreakdown.evaluation` からそのまま公開する。これは評価済み truth の分解であって、新しい永続化値ではない。adapter は値を合成せず、workspace/project evaluation の写像だけを行う。

## matrix 設計

測定 gesture は `syn.control.subscribe`/`syn.control.dispatch` と `syn.project.undo`/`redo`/`save`/`reload` を通す。automation lane topology だけは production `ProjectOp` で構築し、測定観測は subscription projection と reload 後 projection で行う。Send create は production `ProjectOp::Routing` で行い、undo は `syn.project.undo` endpoint で行う。
