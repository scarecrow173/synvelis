---
id: "DESIGN-Sv274ScriptEditorGpui01"
type: "design"
status: "approved"
title: "sv274-script-editor-gpui-scenario — GPUI semantic lane の設計"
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
    - "docs/test-specs/sv-script-04-script-editor.md"
  derived-by:
    - "docs/test-specs/sv274-script-editor-gpui-scenario.md"
---

# sv274-script-editor-gpui-scenario — GPUI semantic lane の設計

## 設計判断

### production op path を使う

Script Editor の open は test から `SynvelisApp::op_script_editor_visual` を
直接呼ばない。`GpuiDriver::intent_sink(main_window)` に
`syn.script-editor.visual{action:"open"}` の typed `Intent` を入れ、
`WindowLifecycle::Action` → `NativeShell::handle` → runtime service の製品経路を
通す。これにより direct spec mount を NR-06 証拠にしないという要件を満たす。

### test-local host は production と同じ driver seam に限定する

`GpuiScriptEditorTestHost` は test 内に閉じた `ScriptEditorHost` 実装で、
`GpuiDriver` clone の `create_view_window`/`update_view` に委譲する。これは
`synvelis-native.rs` の production host と同じ seam だが、bin 側 private 実装を
再利用せず、production に test 用 auto-open/env gate を追加もしない。

### shell delivery を持つ settle を test 内に作る

`GpuiGuiTest::settle` の既定 handler は no-op で、`NativeShell` に event を
配送しない。production-path scenario では `GpuiObserver::settle` に
`Rc<RefCell<NativeShell>>` を capture した handler を渡し、driver event を
`NativeShell::handle(event, driver)` へ配送する。observer は Action intent を
記録してから同じ event を shell へ渡すため、semantic drain と shell consumption
を両立できる。unsafe や RefCell reentrancy workaround は使わない。

### authority は test-only fixture に閉じる

analyzer は closure fixture で、`ScriptApiModel` 由来の definition/API rows と
成功・stale・unsupported を制御する。`synvelis-app` に新規依存を追加せず、
native analyzer/外部プロセス/FFI を接続しない。native analyzer 自体の正しさは
PR 748 の CLI/adapter evidence に分離されたままである。

## receipt 語彙衝突の root cause と修正

scenario 初期版では `svscript.api/select` の intent は正しく観測できたが、
ViewHost snapshot が `phase=Rejected`、`selected=None` となった。原因は
`syn.script-editor.action` 成功 Result が `data.status` に analyzer 状態語
（`idle`/`ready`）を入れていたことである。`CommandReceipt::from_result` は
`data.status` を receipt 語彙（`accepted`/`queued`/`applied`/`rejected`/
`unsupported`）として decode するため、`idle`/`ready` は unrecognized status
として terminal `Rejected` に写像され、selection rollback を起こしていた。

consumer 調査では、repo 内の `syn.script-editor.action` consumer は
`service.rs`/`shell.rs` の routing と `sv274_script_editor_wiring.rs`、仕様記述
のみだった。成功 Result の `status` を analyzer 状態として読む実 consumer は
wiring test の assertion だけで、error details の `status` を読む test が別に
存在した。したがって修正は script editor op 結果経路に限定し、

- 成功 Result の `status` は domain mutation が同期完了したことを示す
  receipt 語彙 `"applied"` とする
- analyzer 状態は `analyzer_status` に保持する
- error details では既存 `status` を残しつつ `analyzer_status` を additive に
  追加する

とした。`status` を analyzer 状態語のまま残すことは receipt decode と両立
しないため、この一点だけは互換維持できない。repo 内 consumer は test assertion
のみで、同 test を新契約へ更新した。無関係な op の status 語彙は変更しない。

## spec refresh と evidence 分離

`ScriptEditorAuthority` と document state は app 内の authoritative state、
`ViewHost` の table selection は view-local semantic state、GPUI draw plan は
renderer に渡る projection である。test はこれらを混同せず、

1. semantic intent（minted target/action/params）
2. product state 由来の spec refresh（status/source/detail/table presence）
3. ViewHost の receipt commit（selection/phase）
4. driver/capability honesty（`GpuiSimulated` + `SemanticAction`/`MultiWindow`）

を別々に観測する。drawn plan は pixel capture ではなく semantic render plan
として扱い、real OS/pixel/IME evidence へ昇格しない。
