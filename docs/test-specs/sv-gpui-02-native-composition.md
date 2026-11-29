# SV-GPUI-02 native composition authority テスト仕様

Status: partial slice（`Refs synvelis#176`）

## Headless deterministic

対象: `crates/synvelis-app/tests/plugin_dock.rs`

- open が `(view, window, plugin.editor, slot)` を持つ `NativeSlotProjection::Bind` を出す。
- detach が `Unbind` を出し、slot/session lease は保持される。
- cross-window reattach が旧 owner `Unbind`、fresh slot `Bind` を出し、旧 slot が Released になる。
- view close が `Unbind` を出し、現行 slot が Released になる。
- project boundary が旧 project panel の `Unbind` と slot releaseを行う。
- 既存 open/hide/show/redock/window-loss/session/lease/save/restore 非回帰を維持する。

## GPUI-simulated

対象: `crates/synvelis-app/tests/plugin_dock_contract_gpui.rs`（`gpui-test` feature）

- production spec を `ViewHost + create_view_window` で mount し、`NativeSlotProjectionState` 経由の bind で renderer geometry/Visible projectionを観測する。
- product Hidden で `plugin.editor` が painted tree から外れ、canonical ledger visibility が Hidden に suppress される。
- product Attached で同じ key/binding が Visible に再投影される。
- `NativeSlotProjectionState` 経由の unbind で Hidden suppression を観測する。
- unknown window/slot、duplicate key、already-bound slot、foreign window slot、released slot を拒否する既存 matrix を維持する。

## uitest / native composition

対象: `crates/synvelis-app/src/bin/synvelis-native.rs`, `src/uitest.rs`, `src/shell.rs`

- normal path と uitest path が同じ `compose_app` で canonical authority を注入する。
- uitest `SynvelisTestApp::new_with_native_projection` が同じ projection drain/apply seamを通す。
- compile/lint/test laneで構造を検証するが、external real GUI 受入は行わない。

## 判定してはいけないこと

fake/headless/GPUI-simulated/uitest/static build の Passを、real OS window、real child HWND、pixel、input、IME、popup、PD-01〜07 verdict、production native dock Passに転用しない。
