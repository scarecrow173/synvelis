# SV-GPUI-02 S5 — native composition authority evidence

Date: 2026-11-29
Branch: `feat/176-native-composition-authority`
対象 Issue: `synvelis#176`（partial slice。Issue は close しない）
検証 worktree: `G:/orca/workspaces/synvelis/sv176-native-composition-authority`
OS/toolchain: Windows 11 / MSYS2, rustc 1.99.1, cargo 1.99.1
merge 取込後 local HEAD（最終検証開始時）: `454a65b63254617974d0d1c6cf25905f748a1ecc`
ruviform resolved SHA: `511e1a7944c35797942ba065c092b9263067c48a`（この slice は pin bump なし）

## 目的と範囲

本 evidence は、`synvelis-native` composition と `rvf.uitest.v1` composition が GPUI driver の canonical shared surface を単一の `NativeSlotAuthority` として `SynvelisApp` へ注入し、PluginDock panel lifecycle が `plugin.editor` native slot の bind/unbind intent を driver へ投影できることを記録する。

本 slice は headless deterministic、GPUI-simulated semantic/layout、uitest composition wiring、static native build/link の証拠だけを対象とする。real OS window、real child HWND、native container、pixel、input、IME、popup、PD-01〜07 verdict、production native dock、市販 plugin、Issue close は対象外であり、本ファイルのどの Pass もそれらの受入へ転用しない。

## 実測した構造

- `SynvelisApp::install_gpui_native_slot_authority` は caller が渡した `GpuiDriver::surface()` の shared handle を `Rc<RefCell<dyn NativeSlotAuthority>>` として install し、同じ handle を返す。production composition が fresh/disconnected `GpuiSurfaceAdapter::new` を authority として construct する経路はない。
- `compose_app` は `NativeShell::new` が app を seal する前にこの injection を実行する。normal native lane と uitest lane は同じ `compose_app` を通る。
- `PluginDock` lifecycle は `NativeSlotProjection::{Bind, Unbind}` を `NativeSlotProjectionQueue` に emit する。`Bind` は `ViewInstanceId`、`WindowId`、`ComponentKey`、`SurfaceSlotId` を保持し、projection 時に製品 identity を再導出しない。
- `NativeSlotProjectionState` は composition root 側の narrow applicator として queue entry を driver の `bind_native_slot` / `unbind_native_slot` へ適用する。applicator は composition が自分で apply した binding の冪等性だけを管理し、slot/lease truth、lease mint/validate/redeem、generation validation を持たない。これらは引き続き canonical surface ledger/driver に閉じる。
- open/ensure-slot、close、detach、cross-window reattach/redock、window loss、project boundary、view close が queue に対応する bind/unbind transition を出す。hide/show は bind/unbind せず、declarative product spec が `Hidden` で `plugin.editor` component を外し、`Attached` で同じ key を戻す。renderer が既存 binding の visibility projection/suppression を行う。
- `run_loop` は shell event handling 後に shell queueを drain して GPUI driver へ apply する。uitest laneも同じ projection applicator seamを通し、test では recorder applicator を注入できる。

## Headless deterministic evidence

`crates/synvelis-app/tests/plugin_dock.rs` で、fake/test-injected authority と fake editor host により次を決定的に検証した。

- open/ensure-slot が slot materialization 後に `(view, window, plugin.editor, slot)` を持つ `Bind` projection を emit する。
- close が editor close、unbind projection、canonical authority 経由の slot release、panel removal を行う。
- detach が `Unbind` を emit しつつ slot/session を保持する。
- cross-window reattach/redock が旧 owner `(window,key)` の `Unbind`、canonical authority 上の旧 slot release、新 owner fresh slot declare、新 slot `Bind` に収束する。
- window loss、project boundary、view close が対応する `Unbind` と slot release/convergence を行う。
- stale/revoked/released slot、panel 横断 `SessionBusy`、unsupported/host-loss honesty、PD-07 logical save/restore、DSP/Project/RT 非干渉の既存 deterministic coverage を維持する。

これらは fake/headless evidence であり、OS window や native child HWND evidence ではない。

## GPUI-simulated evidence

`crates/synvelis-app/tests/plugin_dock_contract_gpui.rs`（`gpui-test` feature）で次を検証した。

- composition injection seam に渡した authority で declare した slot を、同じ `GpuiDriver::surface()` canonical shared surface から観測できる。parallel product ledger は存在しない。
- production `plugin_dock_screen_spec` を mount し、`plugin.editor` binding を first paint 前に適用すると、renderer projection が canonical ledger に non-empty geometry と `Visible` を書き、`GeometryChanged` / `VisibilityChanged` event が残る。
- product `Hidden` session state で declarative spec から native slot component が外れ、canonical ledger visibility が `Hidden` に suppress される。product `Attached` で同じ binding/key が再び `Visible` に投影される。bind/unbind の lease churn ではない。
- projection unbind 後の repaint で slot visibility が `Hidden` に suppress される。
- unknown window、unknown/phantom slot、duplicate key、already-bound slot、foreign/cross-window slot、released/stale slot の bind は driver/canonical ledger が拒否する。
- 非 Windows では canonical `declare_slot` の defined refusal（`SlotError::Unsupported`）を固定する。silent skip ではない。

`gpui-test` は raw parent handle を capture しないため、この lane は lease/redeem、native container、child HWND、pixel、input、IME、popup evidence を生成しない。semantic/layout projection evidence に限定する。

## uitest / composition wiring evidence

`crates/synvelis-app/src/uitest.rs` の `native_projection_reaches_injected_uitest_applicator` は、uitest composition でも同じ event pass で projection drain/apply seam に到達することを recorder applicatorで確認する。`SynvelisTestApp::new` は backward-compatible no-op applicator constructorとして残し、production/uitest injection は `new_with_native_projection` を使う。

この evidence は external-control seam と composition wiring の確認であり、実 Window、実 child HWND、native dock、PD verdict evidence ではない。

## Canonical validation lanes（Windows 11、canonical = mise）

`merge origin/main` 後の working treeで実行した。詳細ログはローカル `/tmp/final-verify.log`、summary は `/tmp/final-verify-summary.txt`。

| lane | exit | verdict / 記録 |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | **InfrastructureFailure** — Windows `os error 206`（ファイル名または拡張子が長すぎます）で workspace-wide cargo fmt process が起動失敗。rustfmt violation ではないため Pass に読み替えていない |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 0 | Pass（`-D warnings`） |
| `mise run test synvelis-app` | 0 | Pass。`tests/plugin_dock.rs` は 37 passed / 0 failed を含む全 test binary pass |
| `mise run check-app-native` | 0 | Pass |
| `mise run lint-app-native` | 0 | Pass（`-D warnings`） |
| `mise run build-app-native` | 0 | Pass（static build/link evidence。実窓実行証拠ではない） |
| `mise run check-app-gpui` | 0 | Pass |
| `mise run lint-app-gpui` | 0 | Pass（`-D warnings`） |
| `mise run test-app-gpui` | 0 | Pass。`tests/plugin_dock_contract_gpui.rs` は 6 passed / 0 failed（canonical injection、first-paint geometry/Visible、declarative hide/show、unbind suppression、refusal matrix） |
| `mise run check-app-uitest` | 0 | Pass |
| `mise run lint-app-uitest` | 0 | Pass（`-D warnings`） |
| `mise run test-app-uitest` | 0 | Pass。`native_projection_reaches_injected_uitest_applicator` を含む全 test binary pass（uitest unit binary は 27 passed / 0 failed） |
| `mise run check-headless-deps` | 0 | Pass（`no GUI framework deps in 12 headless crates`） |

## 補助証拠（canonical = mise ではない）

`cargo fmt -p synvelis-app -- --check`: exit 0（scoped rustfmt。canonical failure の切り分け用補助証拠であり、canonical = mise ではない）

## Non-claims / 残作業

- real OS window、real child HWND、native container、pixel、input、IME、popup、PD-01〜07 verdict、production native dock、市販 plugin、AU 実機、macOS/Linux GUI-L2 は未実施/Deferred/NotRun。本 slice の headless/GPUI-simulated/uitest/static build Pass をそれらへ昇格しない。
- production plugin registry/loader、same-instance `PluginEditorHost`、Mixer 実 insert/open UX、L1/L0 real ABI wiring、rf#631 real scenario JSONL は後続。
- AC1/AC7 の real gate、AC4/AC8 の merge後 exact-head CI gate は Coordinator/後続工程に残る。
- `ui/vendor/ruviform/REV` stale vendor と `check-ruviform-rev` は scope 外。`ui/vendor/ruviform/` と `Cargo.lock` は変更していない。
- docs index（`docs/**/README.md`）は Worker contract どおり編集/再生成していない。Coordinator が統合時に整備する。
