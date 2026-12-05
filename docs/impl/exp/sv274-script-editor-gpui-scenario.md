---
id: "IMPL-Sv274ScriptEditorGpuiExp01"
type: "impl"
status: "approved"
title: "sv274-script-editor-gpui-scenario — experiment record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements:
    - "docs/specs/sv274-script-editor-gpui-scenario.md"
---

# sv274-script-editor-gpui-scenario — experiment record

## 観測した判断

- `GpuiObserver::settle` は Action intent を observer 側へ記録した後に同じ
  event を consumer handler へ渡すため、`NativeShell` 配送と semantic
  `drain_intents` を二重 authority にせず両立できた。
- open op を main window の `IntentSink` に入れると、1 turn 目で op、
  2 turn 目で Script Editor window lifecycle、3 turn 目で attach/spec 関連の
  後続が安定して観測できた。test は固定 3 turn を使い、wall-clock sleep は
  使っていない。
- `GpuiDriver` clone を持つ test-local `ScriptEditorHost` は、production
  composition と同じく `create_view_window`/`update_view` へ委譲できた。
  shell が保持する driver trait objectと GPUI test observer の所有関係を
  崩さずに済んだ。

## 失敗と修正

初期の production-path scenario では、`svscript.api/select` intent は
`(target="svscript.api", action="select", params={"row":0})` と正しく
観測できた一方、ViewHost snapshot が `phase=Rejected`、`selected=None` に
なった。FakeDriver wiring は product state の更新を見ていたが、ViewHost に
実 wire Result を delivery する receipt commit までは検証していなかった。

原因は `syn.script-editor.action` 成功 Result が `data.status` に analyzer
状態語 `idle`/`ready` を入れていたことである。`CommandReceipt::from_result`
はこのキーを receipt 語彙として decode するため、`idle`/`ready` は
unrecognized status から `Rejected` に写像され、selection rollback を起こす。
これは test を通すための表示問題ではなく、op 結果契約の衝突だった。

Coordinator の lease 拡張後、op 結果の所有者である `ui_ops.rs` で成功
`status` を `applied` に修正し、analyzer 状態を `analyzer_status` に保持
する形へ直した。consumer 調査では repo 内の成功 Result `status` 依存は
wiring test assertion のみで、error details `status` の reader は別途存在
した。error details 側には既存 `status` を残しつつ `analyzer_status` を追加
したため、破壊的変更は成功 Result の `status` 意味修正に限定される。

修正後、headless wiring の新しい回帰 test は実 wire Result event の
`ViewHost::deliver_event` が live receipt として decode され、row selection
が `Some(0)`・`CommandPhase::Applied` に commit されることを確認した。
GPUI scenario でも select/toggle/analyze の成功 action が `Applied` になり、
spec refresh と semantic intent observation が両立した。

## 残件

実 Editor widget、テキスト編集、IME、Focus、Undo、DPI、pixel/golden、
real OS input、production analyzer injection、3OS/配布は本 slice では
NotRun/Unsupported のままである。canonical mise lane と最終 SHA は
`evidence/sv274/script-editor-gpui-scenario-ledger.md` と PR 本文に記録する。
