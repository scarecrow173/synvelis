---
id: "TSPEC-sv122ac1matrix0001"
type: "test-spec"
status: "approved"
title: "sv122 AC1 Pan/Mute/Solo binding matrix test spec"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
  verifies:
    - "docs/specs/sv122-pan-mute-solo-binding-matrix.md"
  references:
    - "crates/synvelis-app/tests/pc_c4_06_control_op_surface.rs"
    - "crates/synvelis-app/tests/view_mount.rs"
    - "evidence/sv122/pan-mute-solo-binding-matrix-verification.md"
---

# sv122 AC1 Pan/Mute/Solo binding matrix test spec

## Feature: five-role endpoint matrix

`five_role_endpoint_matrix_survives_history_and_reload` は Fader/Pan/Mute/Solo/SendLevel について、endpoint write/commit、fresh-view projection、Undo/Redo、Save/Reload、automation lane evaluation/reload を通す。projection は base を保ちながら automation・`reference_source: Automation`・評価済み normalized value を示す。

## Feature: Pan first explicit use

`pan_mute_solo_endpoint_authority_observation` は Pan target が事前に存在しないこと、`ProjectOp::SetStripPan` で canonical target が作られること、seed による center pan regression がないことを確認する。

## Feature: driver-neutral rows

`mixer_adapter_discovers_pan_and_send_level_targets` と `mixer_strip_targets_resolve_by_role_and_owner` は Pan/SendLevel continuous row と Mute/Solo boolean row が canonical target key を載せることを確認する。pixel/layout 証拠ではない。

## Feature: send atomicity

`send_create_failure_and_success_undo_stay_atomic_through_app_endpoint` は trailing unknown send を含む production routing transaction が project/revision/history を不変に保ち、orphan target を残さないことを確認する。成功 Send create は `syn.project.undo` 1 回で project JSON が直前状態へ戻り、send target/connection/config が一体で消えることを確認する。

## 非対象 evidence

実 GUI-L2、EXT-L3、実 plugin ABI/OS、AudioLens、2Window、Realtime/Offline、DSP 音声出力は本 spec の Pass 条件に含めない。
