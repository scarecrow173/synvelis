# PD-01/PD-02 Native Dock blocker gate (synvelis#176)

Date: 2026-12-09. Lane: `test-pd-native-dock-gate`. Status: **executed blocker gate — PD-01/PD-02 Native Dock は Unsupported。Pass/NotRun/Unsupported を昇格しない。**

この evidence は、ruviform resolved SHA `4370bd7cebfb53b21e2e196a2e53580b5c3f9524`・synvelis base SHA `c8078dbe7d7b8bb8616799dd49931d9e161dae98` で、PD-01/PD-02 が現在どこで fail-closed になるかを production composition に沿って再実行可能な形で固定する。`execution: pass` は blocker oracle が期待どおり typed evidence を記録したことだけを意味し、Native Dock capability の Pass ではない。

## 結論

- PD-01 (VST3) Native Dock: **Unsupported**
- PD-02 (CLAP) Native Dock: **Unsupported**
- child HWND / screen-composited pixels / focus / real input / Project・RT 非干渉: いずれも **NotRun**
- real OS window / GPUI pixel oracle には到達していない。理由は環境欠落ではなく、legitimate same-instance activation と docked editor open の両方が先に upstream/consumer seam で閉じるためである。

## 実行 lane と証跡

実行コマンド:

```sh
SYNVELIS_PD_GATE_OUT=evidence/sv176 mise run test-pd-native-dock-gate
```

lane 内部のコマンドは次の 3 件で、すべて exit 0 だった。

1. `cargo build --locked -p synvelis-plugin-test-l1-runner`
2. `cargo test --locked -p synvelis-app --test tim03_real_abi_process_oracle -- --test-threads=1 --nocapture`
3. `cargo test --locked -p synvelis-app --test plugin_dock_probe production_registry_ -- --test-threads=1 --nocapture`

machine-readable 証跡:

- `evidence/sv176/pd-01-02-native-dock-gate.jsonl`
- `evidence/sv176/pd-01-02-native-dock-gate.summary.json`

run header は OS `win32`、arch `x64`、ruviform resolved SHA `4370bd7cebfb53b21e2e196a2e53580b5c3f9524`、synvelis SHA `c8078dbe7d7b8bb8616799dd49931d9e161dae98` を記録する。この SHA は lane 実走時点の HEAD であり、lane 追加差分自体は未 commit の working tree にあった。commit 後の厳密な再現は、その PR HEAD で同じ `mise run test-pd-native-dock-gate` を再実行した新しい header を正とする。本 evidence は blocker の内容と再現入口を固定するもので、対象 SHA の acceptance ledger ではない。

## artifact identity と verdict

VST3 artifact は `ruviform_plugin_test_vst3.dll`、SHA-256 `7227ee7ac8089a5cddcc739e567868f44b3db3ee0a33b689aa2937db16c2ce44`、vendor `Ruviform Test`、version `0.0.0`。CLAP artifact は `ruviform_plugin_test_clap.dll`、SHA-256 `b823a3fa6185291f1afb188e90f21903955838e69a152dd9d04689e955d76471`、vendor `Ruviform Test`、version `0.0.0`。path はこの worktree の `target/debug/` 以下の使い捨て build artifact であり、証跡は machine-readable JSONL の `path` を正とする。

| Case leg | plugin descriptor | 到達地点 | verdict |
| --- | --- | --- | --- |
| PD-01 / `production-l0-endpoint-vst3` | `test_gain`, id `218a4f6d7c3b059ef1a24c68b9d37e51` | scan/lifecycle/bus validation は通過。production in-process routing の endpoint 準備で `EndpointUnavailable`、activation は `PluginUnavailable` に fail-closed | Unsupported |
| PD-02 / `production-l0-endpoint-clap` | `test_gain`, id `org.ruviform-test.clap-test-gain` | scan/lifecycle/bus validation は通過。production in-process routing の endpoint 準備で `EndpointUnavailable`、activation は `PluginUnavailable` に fail-closed | Unsupported |
| PD-01 / `production-same-instance-vst3-test_editor` | `test_editor`, id `624c8a3f1e9d057ba6f348d9c2e75b81` | Synvelis test-only fixture L1 runner 上では routing activation と same live instance 解決に到達。`syn.plugin_dock.open` の docked open が `editor adapter declined: operation unsupported by adapter` | Unsupported |
| PD-02 / `production-same-instance-clap-test_editor` | `test_editor`, id `org.ruviform-test.clap-test-editor` | Synvelis test-only fixture L1 runner 上では routing activation と same live instance 解決に到達。`syn.plugin_dock.open` の docked open が `editor adapter declined: operation unsupported by adapter` | Unsupported |

`test_gain` を使う L0 leg は audio routing endpoint の判定であり、editor capability の判定ではない。editor leg は preflight どおり `test_editor` を使う。両 leg を混ぜて Pass/Fail 判定しない。

## axis 別 verdict

| axis | PD-01 | PD-02 | 根拠 |
| --- | --- | --- | --- |
| production load/scan/lifecycle | Pass | Pass | 実 ABI artifact を production host bridge で scan/lifecycle 実行 |
| production same-instance routing (L0) | Unsupported | Unsupported | `create_sendable` が `None`、`prepare_endpoint` が `EndpointUnavailable`、activation fault `PluginUnavailable` |
| same-instance routing (test-only L1 control) | Pass | Pass | test-only fixture runner で endpoint activation と `StablePluginInstanceId` 解決に到達 |
| docked editor open | Unsupported | Unsupported | upstream L1 adapter/wire が `Docked` を実装しない |
| Mixer operation | NotRun | NotRun | 製品 Mixer から plugin insert/open を実行する製品 Command/UX が未実装。test は `ProjectOp::InsertProcessor` を直接適用する |
| real child HWND | NotRun | NotRun | docked open 以前に停止 |
| screen-composited pixels | NotRun | NotRun | real child HWND なし |
| focus/input | NotRun | NotRun | real child HWND なし |
| Project/RT 非干渉 | NotRun | NotRun | legitimate same-instance docked editor run なし |
| Native Dock Pass | なし | なし | Unsupported/NotRun を Pass にしない |

## first failure と不足 seam

1. **実際の production composition が使う L0 in-process route は endpoint を作れない。** `synvelis-native` の `compose_product_routing` は explicit registry を `ProductPluginComposition::in_process` として組み立てる。pin された ruviform の VST3/CLAP adapter は `create_sendable` を `None` のままにする（VST3: `ruviform-plugin-vst3/src/host.rs`、CLAP: `ruviform-plugin-clap/src/host.rs`。どちらも raw pointer/`!Send` を理由に Send endpoint を作らない）。このため `prepare_endpoint` は `HostError::EndpointUnavailable`、Synvelis routing activation は typed `PluginUnavailable` に落ちる。ここが実製品経路の first failure である。
2. **L1 out-of-process control route を使っても `Docked` は upstream 未実装。** `ruviform-plugin-core/src/wire.rs` は `OpenGuiMode::Docked` を wire vocabulary として定義するが、「defined, unimplemented」と明記し、child は `Err(HostError::Unsupported)` を返す。`ruviform-plugin-host/src/editor_session.rs` も L1 の docked/reattach refusal を明示する。したがって test-only L1 runner で same live instance まで到達しても、docked open は defined `Unsupported` で止まる。Floating/Generic fallback は Dock pass にしない。
3. **現行 L1 runner は production generic artifact runner ではない。** upstream runner binary は compile-time fixed で fixture cdylib を runner 同居 path から解決し、plugin path argv を取らない。Synvelis 側の `synvelis-plugin-test-*-l1-runner` も test-only fixture runner である。よって L1 leg は upstream seam の対照証拠であって、製品が arbitrary explicit artifact を production L1 child で serveできる証拠ではない。
4. **consumer 側にも後続 seam がある。** `syn.plugin_dock.open` は既存の `StablePluginInstanceId` を要求するが、製品 Mixer には plugin insert/open を製品 Command へ結ぶ UX/operation がまだない。これは upstream blocker 解消後に必要な Synvelis 側残作業であり、現在の first failure ではない。

upstream 側の不足 seam は `scarecrow173/ruviform` issue `1242` として起票した。対象は production generic L1 runner/launcher contract、`OpenGuiMode::Docked` の実装または動的 capability contract、docked editor attach/resize/close/focus 境界である。

## 境界

- この lane は headless production-composition evidence であり、real OS window evidence ではない。
- upstream `rf631.plugin-dock-real` の in-process real-window evidence は consumer production evidence に昇格しない。
- interactive real window を今回実行しなかったのは環境判断ではなく、legitimate run が window/slot bind 以前に Unsupported で閉じるためである。NotRun は environment_blocked ではなく upstream/consumer seam blocked として読む。同一 worktree で `mise run test-app-uitest-ctl` を実行し、stdio/TCP doctor はともに `pass`・`real-window`・`gpui-windowed` だった。したがって PD rows が real window に到達しなかった原因は interactive desktop の欠落ではない。
- PD-03〜PD-07 はこの lane の対象外で、いずれも既存 frozen definitions どおり Real OS/Real Plugin は NotRun のままである。
