# SV-GPUI-02 native composition authority 仕様

Status: partial slice（`Refs synvelis#176`）

## 必須構造

1. `synvelis-native` composition は `GpuiDriver::surface()` の shared surface を `SynvelisApp::set_native_slot_authority` に注入する。
2. `PluginDock` は注入された同一 handle を clone して使い、独自 ledger を作らない。
3. `rvf.uitest.v1` composition は normal composition と同じ注入経路を通る。test は fake authority / fake editor host を同じ seam に注入できる。
4. panel lifecycle は `NativeSlotProjection` queue に bind/unbind intent を出す。各 `Bind` は `ViewInstanceId`、`WindowId`、`ComponentKey`、`SurfaceSlotId` を持つ。
5. composition root は queue を drain し、`NativeSlotProjectionState` を通じて concrete driver の `bind_native_slot` / `unbind_native_slot` へ適用する。
6. slot/lease validation は driver の canonical surface ledgerに閉じる。projection queue や projection state は slot/lease truth ではない。

## 振る舞い

- open/attach/redock では現在の owner window と generation-carrying slot id を bind する。
- detach/window-loss/project-boundary/view-close では対応する window/key を unbind する。
- cross-window redock は旧 owner の unbind、旧 slot release、新 owner slot declare、新 slot bind の順序を lifecycle 上で観測できる。
- hide/show は binding を維持し、declarative spec の native-slot region 有無を通じて renderer visibility projection に委ねる。
- stale/foreign/released slot は `bind_native_slot` が拒否する。product は事前に自分の ledger で無効化しない。

## 証拠分類

- headless fake authority: lifecycle/identity/ledger 不変式の決定的証拠。
- GPUI-simulated: semantic/layout projection、bind/unbind、hide/show suppression、stale/foreign/released refusal の証拠。
- uitest: external-control seam が同じ composition/authority/projection applicator を通る build/runtime wiring 証拠。
- native build/link: production composition の静的 compile/link 証拠。

いずれも real OS window、real child HWND、pixel、input、IME、popup、PD-01〜07 verdict、production native dock の証拠ではない。
