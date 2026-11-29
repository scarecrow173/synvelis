# SV-GPUI-02 native composition authority 設計

Status: partial slice（`Refs synvelis#176`）  
Date: 2026-11-29

## 目的

`synvelis-native` / `rvf.uitest.v1` composition が、GPUI driver の canonical shared surface を単一の `NativeSlotAuthority` として `SynvelisApp` に注入し、PluginDock panel の `plugin.editor` native slot を driver の `bind_native_slot` / `unbind_native_slot` へ投影できる構造を定義する。

この slice は headless / GPUI-simulated / uitest / static native build-link の構造証拠を対象とし、real OS window、real child HWND、pixel、input、IME、popup、PD-01〜07 verdict、production native dock の受入とはしない。

## 責務境界

- **canonical slot/lease authority**: `GpuiDriver::surface()` が返す `SharedSurface`。production composition はこれを `Rc<RefCell<dyn NativeSlotAuthority>>` として `SynvelisApp::set_native_slot_authority` に一度だけ注入する。panel-private registry や並行する第二 ledger は作らない。
- **panel lifecycle authority**: `PluginDock`。slot declare/ensure/lease/release、editor session、window loss、redock、project boundary の収束を所有する。
- **projection intent**: `NativeSlotProjection::{Bind, Unbind}`。`ViewInstanceId`、`WindowId`、`ComponentKey`、`SurfaceSlotId` を失わずに app 側 lifecycle から composition root へ運ぶ。queue は slot/lease authority ではなく、app→driver の projection plumbing にすぎない。
- **driver binding authority**: `GpuiDriver::bind_native_slot` / `unbind_native_slot`。stale slot、foreign slot、released slot、duplicate binding の検証は upstream driver と canonical ledger に残す。product は検証を重複実装しない。
- **renderer projection**: bound slot への geometry/clip/visibility 投影。hide/show は declarative spec 上で `plugin.editor` region を外す/戻すことで、同じ binding のまま renderer suppression/projection に委ねる。
- **test injection**: headless lane は同じ `set_native_slot_authority` seam に fake authority を、同じ `set_plugin_editor_host` seam に fake editor host を注入する。uitest lane は同じ composition を使い、projection applicator だけを GPUI driver または recorder に差し替える。

## ライフサイクル投影

- open/restore/attach: panel slot を ensure し、現在の `(view, window, plugin.editor, slot)` を `Bind` として投影する。
- detach: view が unmount されるため `Unbind` を投影するが、slot/session は保持する。
- cross-window redock: 旧 window/key を `Unbind` し、新しい owner window の fresh slot を `Bind` する。旧 slot release と新 slot declare は `PluginDock::relocate` が canonical authority 上で行う。
- window loss / project boundary / view close: panel が退役・slot release される経路で `Unbind` を投影する。view close は editor close 後に slot も release し、runtime identity を残さない。
- hide/show: bind/unbind しない。`PluginDockStatus.session_state == Hidden` のとき declarative spec が native-slot child を持たず、Attached に戻ると同じ key/spec を再び paint する。renderer が canonical ledger へ Hidden/Visible を投影する。

`NativeSlotProjectionState` は composition が自分で適用した binding の冪等性だけを管理する。slot 状態や lease を読む第二 authority ではなく、bind validation は必ず driver/canonical ledger が行う。

## 非対象

production plugin registry/loader、same-instance `PluginEditorHost`、Mixer 実 insert/open UX、real ABI wiring、real OS window/child HWND/pixel/input/IME/popup、PD-01〜07 verdict、rf#631 real scenario JSONL、Issue #176 close はこの slice に含めない。
