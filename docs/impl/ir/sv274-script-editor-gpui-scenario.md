---
id: "IMPL-Sv274ScriptEditorGpuiIr01"
type: "impl"
status: "approved"
title: "sv274-script-editor-gpui-scenario — implementation record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements:
    - "docs/specs/sv274-script-editor-gpui-scenario.md"
---

# sv274-script-editor-gpui-scenario — implementation record

`crates/synvelis-app/tests/scenario_gpui.rs` に Script Editor の GPUI semantic
scenario を追加した。test-local `GpuiScriptEditorTestHost` は production と同じ
`GpuiDriver::create_view_window`/`update_view` seam に委譲し、
`SynvelisApp` + `NativeShell` + test-only analyzer authority を compose する。
open op は `GpuiDriver::intent_sink(main_window)` から発行し、
`GpuiObserver::settle` の handler で driver event を `NativeShell::handle` へ
配送する。direct app function call や direct spec mount を production-path
evidence にしていない。

追加した GPUI scenario は 2 件である。

- `gpui_script_editor_production_path_semantic_scenario`:
  open/mount/attach/initial projection、`svscript.api/select`、
  `svscript.editor/toggle-api` 2 回、`svscript.editor/analyze`、spec refresh、
  receipt `Applied`、driver/capability honesty を pin する。
- `gpui_script_editor_typed_failure_projection`:
  authority 不在の `unavailable`、result revision drift の `stale`、
  completion capability 不足の `unsupported` を GPUI semantic lane で区別する。

scenario が暴いた receipt contract 衝突を `crates/synvelis-app/src/ui_ops.rs`
で修正した。`syn.script-editor.action` 成功 Result の `status` は analyzer
状態語ではなく receipt 語彙 `applied` とし、analyzer 状態は `analyzer_status`
へ移した。error details では既存 `status` を残し、`analyzer_status` を additive
に追加した。変更は script editor action op の結果経路に限定し、他 op の
`status` 語彙は変更していない。

`crates/synvelis-app/tests/sv274_script_editor_wiring.rs` には
`successful_action_result_is_an_applied_receipt_and_keeps_selection` を追加し、
実 wire Result event が `ViewHost::deliver_event` で live receipt として decode
され、table row selection が rollback せず `CommandPhase::Applied` になることを
固定した。既存 wiring test の成功 assertion は `status="applied"` と
`analyzer_status="ready"` を確認する。consumer 調査では repo 内で成功 Result
`status` を analyzer 状態として読んでいたのはこの wiring test のみだった。

補助検証（canonical = mise、最終結果は evidence と PR 本文）として、
`cargo test -p synvelis-app --test sv274_script_editor_wiring` は 4 passed、
`cargo test -p synvelis-app --features gpui-test --test scenario_gpui
gpui_script_editor` は 2 passed を確認した。docs index は編集していない。
