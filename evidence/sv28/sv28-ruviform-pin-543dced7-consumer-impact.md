# sv28 ruviform pin 543dced7 consumer impact classification

- 記録日: 2026-12-05
- before pin: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- after pin: `543dced72218c93df510896a618024fe4eb80748`
- 対象 range: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677..543dced72218c93df510896a618024fe4eb80748`

## dependency boundary

| upstream area | Synvelis での位置付け | range 内差分 | consumer impact 分類 |
| --- | --- | --- | --- |
| Rust crates | `Cargo.toml` で branch 追従の git dependency。36 package が lockfile に入る | `crates/` diff 0 files。upstream `Cargo.lock` diff 0 files | public API/behavior/feature/dependency の Rust source 変更なし。adapter fix の要不要は diff ではなく canonical lane 実測で判定する。 |
| TIM/plugin fixture graph | TIM-03/TIM-04/PC-C4 の host、runner、fixture cdylib graph | `crates/ruviform-plugin-*` diff なし。wire protocol/fixture contract diff なし | 契約変更は確認されないが、36 package rev bump で artifact が再 build される。`test-tim04-real-abi`、`test-tim04-l1`、`test-tim03-l1`、`test-pc-c4-l1` で実走非回帰を確認する。 |
| virtual audio driver / PowerShell harness / probe workflow | upstream EXT-L3 measurement surface。consumer workflow は pinned ruviform checkout から driver/harness を provision する | `common.cpp` capability 変更、`TestDevice.ps1` eject/capability/veto artifact、`Invoke-FaultCases.ps1` eject precheck + remove/recreate fallback + stimulus detail 分離、workflow/README 説明更新 | 本 bump の主要な意味付け。後続 sv#115 post-rf1191 provisioned rerun の入力になるが、本 slice で provisioned rerun は実行しない。Synvelis endpoint acceptance、device-loss recovery、open-stream typed invalidation、manual reopen capability の verdict へ転用しない。 |
| consumer-verify / rf#281 OBS wiring | upstream consumer verification workflow と contract test | workflow、contract test、docs/evidence の変更 | upstream evidence として記録するのみ。Synvelis 側 Pass、cross-consumer exact tuple、consumer-verify exact run の証拠にしない。 |
| rf#1171 ADR | upstream 非有限 PCM policy seam の配置判断 | docs/ADR/index のみ | crate source ではない。consumer 採用や製品解釈変更をしない。 |
| legacy `ui/browser-test` / `ui/showcase` | upstream legacy UI 基盤。Synvelis vendor 対象外 | 55 files / 7,386 deletions。Synvelis vendor 対象 5 package の diff は各 0 files | Synvelis の UI 機能退行とはみなさない。vendor sync、frontend build、check/test UI、pin guard で非回帰を確認する。 |
| `ruviform-ui*` vendor packages | `ui/vendor/ruviform` と frontend manifest 経由で rev 整合を取る | `ui/core`、`ui/components`、`ui/binding`、`ui/viz`、`ui/guitest` diff 0 | 機能差分なし。lock/vendor/manifest の revision 一致だけを確認する。 |

## rf#1191 measurement surface の具体分類

- `Removable` / `SurpriseRemovalOK`: test-signed driver が OS へ返す capability である。production Rust semantic ではないが、kernel driver semantic なので harness log の軽微な変更として扱わない。upstream evidence は、`Removable` を function driver が立てる点を test-signed measurement driver 限定の exception と分類している。
- eject precheck: `TestDevice.ps1 -Action eject` は `CM_Request_Device_Eject` invocation を記録する。成功は API invocation の `CR_SUCCESS` であり、devnode absence や stream invalidation を意味しない。
- capability/veto artifact: `device_capabilities=0x...`、`cap_removable`、`cap_surprise_removal_ok`、`configret`、`veto_type`、`veto_name` が artifact に残る。eject veto の理由を後続 artifact で監査できる。
- remove/recreate fallback: eject precheck が veto されても、既存の remove/recreate stimulus へ進む。harness は recovery measurement を degraded にしない。
- detail separation: `deviceResult.detail` は `stimulus=<actual>; eject_precheck=<state>; ...` を前置し、actual stimulus と eject precheck を混同しない。

これらは measurement surface の改善であり、production adapter の defect fix ではない。Synvelis の endpoint acceptance、regression count zero、device-loss recovery 完了、open-stream typed invalidation、manual reopen capability の証拠へ転用しない。

## adapter fix 判定の境界

crate diff が 0 なので、upstream public API/behavior/feature/dependency の変更に起因する consumer adapter fix は探索上は不要と評価できる。前回 `8ed7cd7d` bump でも adapter fix は不要だった。ただしこれは仮説である。最終判定は `mise run verify-full`、`mise run lint-recording-real-input`、TIM/UI/native/gpui lane の exit code と失敗有無を `sv28-ruviform-pin-543dced7-validation-summary.md` に記録して確定する。compile/test 破壊が発生した場合は、lease に crate source が含まれないため、修正前に Coordinator へ範囲拡張を ask する。

## 採用しない seam

- rf#1191 harness の製品解釈への反映。
- virtual endpoint acceptance、device-loss recovery 完了、open-stream typed invalidation、manual reopen capability の Synvelis verdict。
- sv#115 post-rf1191 provisioned rerun。
- rf#1195 consumer-verify exact run、cross-consumer exact tuple、AudioLens pin 更新。
- 実 GUI、実 device、provisioned endpoint、市販 plugin、Native Dock acceptance。
- upstream legacy browser/showcase removal に対応する Synvelis 側 UI 変更。

## wire/fixture contract

range 内に wire protocol、TIM fixture cdylib、runner contract、`crates/ruviform-plugin-*` source diff はなかった。このため consumer adaptation は不要と分類するが、artifact-dependent lane の skip を Pass にせず、dedicated mise lane が fixture/runner を build してテストを実行したことを確認する。lane 実測結果、実行 test 数、ignored 数、evidence JSON の有無は validation summary に記録する。

## post-target drift

Worker freeze 時点では upstream main は fixed target と一致していた。2026-12-05T16:17Z 再測定では `3fcdc3ed2f6cc7a88cb4614ac769dac3044d4c3d` へ進んでいた。`543dced7..3fcdc3ed` は rf#251 closeout evidence 更新と rf#1118 closeout reassessment 3 docs/evidence/index の 3 commits / 12 files / +2,892 / -151 で、`crates/` diff 0 files、upstream `Cargo.lock` diff 0 files。consumer impact はなく、fixed target `543dced7` を維持する。drift 先は本 slice の検証対象にしない。
