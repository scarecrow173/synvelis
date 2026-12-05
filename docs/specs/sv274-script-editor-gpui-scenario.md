---
id: "SPEC-Sv274ScriptEditorGpui01"
type: "spec"
status: "approved"
title: "sv274-script-editor-gpui-scenario — Script Editor GPUI semantic scenario"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements: []
  depends-on:
    - "docs/test-specs/sv-script-04-script-editor.md"
  derived-by:
    - "docs/designs/sv274-script-editor-gpui-scenario.md"
    - "docs/test-specs/sv274-script-editor-gpui-scenario.md"
  verified-by:
    - "docs/test-specs/sv274-script-editor-gpui-scenario.md"
---

# sv274-script-editor-gpui-scenario — Script Editor GPUI semantic scenario

## 目的

Issue #274 の Deferred 残件 SV274-NR-06 として、`gpui-test` feature の
GPUI semantic scenario に Script Editor surface を追加する。direct spec mount
だけでなく、製品 op path（`syn.script-editor.visual` open → adopted
`ViewType::ScriptEditor` mount → semantic action → spec refresh）を
`GpuiGuiTest`/`GpuiObserver` で観測する。

本 slice は semantic evidence の追加であり、実 Editor widget、IME、Focus、
Undo、DPI、pixel/golden、実 OS GUI gate の受入ではない。Issue #274 は OPEN
継続とする。

## diagnostic-first baseline

着手時に確認した baseline は次のとおり。

- base: `origin/main` `031cbc46cecb26fe9927901fd656f7ddf4eccbcb`。
- PR 748（native Luau analyzer + CLI consumer）と PR 773（Script Editor
  composition/dock 配線）は main 入り済み。
- `evidence/sv274/README.md` §3 は NR-04 を Pass（Windows headless
  fixture）、NR-06 を NotRun/Deferred と記録していた。
- 既存 `crates/synvelis-app/tests/scenario_gpui.rs` と
  `tests/common/scenario.rs` には Script Editor surface の参照がなかった。
- `sv274_script_editor_wiring.rs` は FakeDriver + NativeShell で
  open/mount/spec refresh/select/toggle/analyze と typed failure を既に
  検証していた。本 slice はその重複ではなく、不足していた GPUI semantic lane
  を追加する。

## In Scope

- `GpuiGuiTest` の semantic lane で、`GpuiDriver::intent_sink` 経由の
  `syn.script-editor.visual{action:"open"}` を発行する。
- `NativeShell` と test-local `ScriptEditorHost` を `GpuiDriver` に接続し、
  adopted `ViewType::ScriptEditor` の mount・attach・spec refresh を観測する。
- `svscript.api/select`、`svscript.editor/toggle-api`、
  `svscript.editor/analyze` の target/action/params を `drain_intents` で pin
  する。
- status/source/API table/selection detail projection を GPUI draw-plan
  observation で pin する。
- analyzer 不在の `unavailable`、revision drift の `stale`、capability 不足の
  `unsupported` を同じ GPUI semantic lane で区別する。
- scenario が暴いた `syn.script-editor.action` 成功 Result の receipt 語彙衝突を、
  op 結果の所有者である `ui_ops.rs` で修正する。analyzer 状態は
  `analyzer_status` で保持する。
- FakeDriver/headless wiring test で receipt 衝突解消の回帰を追加する。

## Out of Scope

- 実 Editor widget、テキスト編集、IME、Focus、Undo、DPI、pixel/golden、
  real OS input、NativePluginDock、3OS/配布 gate。
- production composition への analyzer/model 注入、`synvelis-script-luau` や
  native Luau analyzer の app 接続、外部 luau-lsp。
- `synvelis-app` への新規依存追加、feature 追加、CI workflow 追加。
- Script VM 実行権限、Grant、project truth への接続。
- docs index（`docs/**/README.md`）の編集・再生成。

## 受入条件

1. open/mount/spec refresh が direct app 関数呼び出しではなく driver/event
   ingress 経由で検証される。
2. `svscript.api/select`、`svscript.editor/toggle-api`、
   `svscript.editor/analyze` の semantic intent が target/action/params まで
   観測される。
3. status/source/table/selection detail projection と spec refresh が
   `GpuiSimulated` evidence として観測される。
4. `unavailable`/`stale`/`unsupported` が typed に区別され、runtime 起動可否と
   混同されない。
5. 成功 action の Result は `CommandReceipt` 語彙と衝突せず、row selection が
   rollback しない。
6. ScenarioReport は driver=`GpuiSimulated`、capabilities=
   `SemanticAction`/`MultiWindow` のみを正直に示し、semantic pass を real OS /
   pixel / IME pass に昇格しない。
7. FakeDriver/headless の既存 typed projection coverage が回帰しない。
