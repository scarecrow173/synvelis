---
id: "TSPEC-Sv274ScriptEditorGpui01"
type: "test-spec"
status: "approved"
title: "sv274-script-editor-gpui-scenario — test spec"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements:
    - "docs/specs/sv274-script-editor-gpui-scenario.md"
  depends-on:
    - "docs/specs/sv274-script-editor-gpui-scenario.md"
    - "docs/designs/sv274-script-editor-gpui-scenario.md"
  verifies:
    - "docs/specs/sv274-script-editor-gpui-scenario.md"
---

# sv274-script-editor-gpui-scenario — test spec

## Feature: Script Editor production-path GPUI semantic scenario

### Rule: open/mount は製品 op path で観測する

- **Example**: `GpuiDriver::intent_sink(main)` に
  `syn.script-editor.visual{action:"open",name:"fixture",language:"luau",text:"play()",cursor:4}`
  を送る → 新しい GPUI window が 1 つだけでき、mounted view id は
  `view-{n}`、shell の `view_window(view_id)` が同じ window を返し、
  window は `Ready`。
- **Example**: 初期 projection は `svscript.editor.status` に
  `analyzer idle`、`svscript.editor.source` に `play()`、API table に
  `play`/`invocable` 行を表示する。

### Rule: semantic action の target/action/params を pin する

- **Example**: `svscript.api.table` row 0 を `select_row` →
  minted intent は `(target="svscript.api", action="select",
  params={"row":0})` 1 件。receipt は `Applied`、selection は row 0、
  `svscript.editor.api-detail` は `play — invocable` で始まる。
- **Example**: `svscript.editor.api-toggle` を invoke → minted intent は
  `(target="svscript.editor", action="toggle-api", params=None)`。
  1 回目で API table が mounted spec から消え、2 回目で戻る。
- **Example**: `svscript.editor.analyze` を invoke → minted intent は
  `(target="svscript.editor", action="analyze", params=None)`。
  analyzer status projection は `ready` と `fixture 1` を含む。

### Rule: typed failure vocabulary を区別する

- **Example**: authority 不在では、runtime/window は Ready でも analyzer
  projection は `unavailable`。Analyze 後も `unavailable` のままで、
  runtime 起動失敗とは区別する。
- **Example**: analyzer が現在 revision と異なる result revision を返す →
  projection は `stale`。
- **Example**: analyzer が completion capability を advertise しない →
  projection は `unsupported` と `completion` を含む。

### Rule: receipt 語彙衝突を回帰検証する

- **Example**: FakeDriver + ViewHost wiring で row select を dispatch →
  `syn.script-editor.action` 成功 Result の `status` は `applied`、
  `analyzer_status` は analyzer 状態（select 時は `idle`）を保持する。
- **Example**: その実 wire Result event を `ViewHost::deliver_event` に渡す →
  live command receipt として decode され、table row selection は rollback
  せず `phase=Applied`。

### Rule: evidence lane を昇格しない

- ScenarioReport は driver=`GpuiSimulated`、capabilities=
  `SemanticAction`/`MultiWindow` のみ。pixel capture、real OS input、IME、
  Focus、Undo、DPI、実 Editor widget は Pass としない。
- FakeDriver/headless Pass は `GpuiSimulated` Pass でも real OS Pass でも
  ない。三者は evidence 上別行で記録する。

## Case 対応

| Case | test | Expected | lane |
| --- | --- | --- | --- |
| SV274-GPUI-01 | `scenario_gpui::gpui_script_editor_production_path_semantic_scenario` | production open/mount/spec refresh、select/toggle/analyze intents、receipt Applied | GPUI semantic |
| SV274-GPUI-02 | `scenario_gpui::gpui_script_editor_typed_failure_projection` | unavailable/stale/unsupported projection | GPUI semantic |
| SV274-WIRE-RCPT-01 | `sv274_script_editor_wiring::successful_action_result_is_an_applied_receipt_and_keeps_selection` | 成功 Result の receipt decodeと selection commit | FakeDriver/headless |
| SV274-NR-04 回帰 | `sv274_script_editor_wiring` 既存 3 test | open/mount/typed failure が回帰しない | FakeDriver/headless |

## NotRun / Unsupported

| 項目 | 状態 | 理由 |
| --- | --- | --- |
| 実 Editor widget・テキスト編集・IME・Undo | NotRun | 本 slice の範囲外。synvelis#114/#267 gate |
| real OS input・Focus・DPI・pixel/golden | NotRun/Unsupported | `GpuiGuiTest` はこれらの capability を申告しない |
| production analyzer injection/native analyzer app 接続 | NotRun | test-only analyzer fixture の境界。PR 748 evidence に分離 |
| 3OS・配布 | NotRun | 本 slice の Required 検証外 |
