# PD-01/PD-02 Native Dock blocker gate (synvelis#176)

Date: 2026-12-10. Lane: `test-pd-native-dock-gate`. Status: **executed blocker gate — PD-01/PD-02 Native Dock は Unsupported。`execution: pass` は Native Dock pass ではない。**

この evidence は、ruviform resolved SHA `4370bd7cebfb53b21e2e196a2e53580b5c3f9524`・synvelis SHA `32ed89398824d9e23e98e82d6b765b748ab544de` で、PD-01/PD-02 が現在どこで fail-closed になるかを production composition に沿って再実行可能な形で固定する。schema は `sv176-pd-native-dock-gate/v2`。`execution: pass` は blocker oracle が fresh な typed evidence を検証したことだけを意味し、Native Dock capability の Pass ではない。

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
- `evidence/sv176/pd-01-02-native-dock-gate.negative-runner-missing.summary.json`

run header は OS `win32`、arch `x64`、ruviform resolved SHA `4370bd7cebfb53b21e2e196a2e53580b5c3f9524`、synvelis SHA `32ed89398824d9e23e98e82d6b765b748ab544de` を記録する。この SHA は hardened gate implementation commit であり、後続の docs/evidence commit は runner や tested Rust code を変更しない。したがって machine-readable artifact の code-under-test identity はこの SHA で固定できる。本 evidence は blocker の内容と再現入口を固定するもので、PR HEAD 全体の acceptance ledger ではない。

## v2 schema と fail-closed 契約

v2 では、lane は実行前に `target/pd-native-dock-gate/work/{l0,l1,logs}` を削除して再作成する。前回実行の `*.jsonl` は ingest されない。

required case は次の 4 件である。各 case について `(case name, source)` pair の exact match で current row exactly-one を要求し、wrong-source ingestion、missing、duplicate、malformed、stale/foreign provenance、`notrun`、`pass`、`fail`、artifact identity の欠落・不一致、`native_dock_pass` や axis の shape drift があれば `execution: fail` summary を書いて nonzero exit になる。同じ case name が別 source にあっても required leg を満たさない。

1. `production-l0-endpoint-vst3`
2. `production-l0-endpoint-clap`
3. `production-same-instance-vst3-test_editor`
4. `production-same-instance-clap-test_editor`

row provenance は正規化せず、schema で明示する。L0 row は gate 直接証跡として `run_id = sv176-pd-native-dock-gate`、`scenario = sv176.pd-native-dock-gate` を持つ。L1 row は nested probe 証跡として `run_id = rf631-plugin-dock`、`scenario = sv176-plugin-dock-probe` を持つ。統合 JSONL は元 row を保持したまま `pd_gate` object を付加し、gate run identity、evidence level、row provenance、evidence file/line を分離する。したがって L1 row の `rf631-plugin-dock` は upstream probe vocabulary の provenance であり、gate run id ではない。

artifact identity も schema の `artifact_identity_contract` で明示する。L0 row では `observed.plugin_artifact.{path,sha256,plugin_id,name,vendor,version}`、L1 row では `observed.artifact`、`observed.artifact_sha256`、`observed.descriptor.{id,name,vendor,version}` を必須とする。`path` は nonempty string、`sha256` は lowercase 64 hex、descriptor/plugin id・name・vendor・version は required case が使う fixture plugin の stable identity と一致しなければならない。build ごとに変わり得る path と sha256 は存在と形式を検証し、stable metadata は期待値と照合する。これらが欠けた row は blocker evidence に昇格しない。

summary の `pd_native_dock` と axes は row evidence から導出する。ただし lane が受け入れるのは現行の unsupported blocker shape だけであり、shape を満たさない row は derive 前に oracle fail にする。`execution: pass` は「現行 blocker の再現と分類が成功した」という lane execution の結果であり、PD-01/PD-02 の Native Dock pass ではない。summary では `pd_native_dock.*.verdict = unsupported`、`native_dock_pass = false`、window/pixel/focus/RT axes = `notrun` である。

## negative control

決定的な oracle control は `mise run test-pd-native-dock-gate-negative` に固定した。node:test suite は positive control に加えて、stale/foreign provenance row、wrong-source ingestion、missing artifact identity、artifact/runner missing が作る `notrun` row、required/non-required row の unexpected `pass`、malformed JSONL、duplicate row、missing row、`native_dock_pass`/axis drift を再現し、いずれも lane が nonzero exit の `execution: fail` になることを確認する。stale artifact の delete/recreate 自体も同じ suite で確認する。

実 lane の runner-missing control として次を実行し、exit 1 を確認した。

```sh
SYNVELIS_TIM03_L1_VST3_RUNNER=/definitely/missing/synvelis-plugin-test-vst3-l1-runner.exe mise run test-pd-native-dock-gate
```

この control では cargo test 側が `notrun` row を書いて exit 0 でも、oracle が `production-same-instance-vst3-test_editor` を current unsupported blocker shape として受け取らず、`evidence/sv176/pd-01-02-native-dock-gate.negative-runner-missing.summary.json` のとおり `execution: fail` で閉じる。この fail は製品の新規不具合ではなく、gate が missing runner evidence を blocker evidence に昇格しなかったことを示す。

runner-missing control は `SYNVELIS_PD_GATE_OUT` を指定せずに実行する。したがって oracle が書く一次出力は `target/pd-native-dock-gate/pd-01-02-native-dock-gate.summary.json` であり、その summary の `output.summary` もこの target path を指す。`evidence/sv176/pd-01-02-native-dock-gate.negative-runner-missing.summary.json` は、その target summary を内容変更なしに byte-for-byte copy した監査用記録である。copy 後に target 側が後続 lane で上書きされても、evidence 側の記録は今回の negative control の fail summary を保持する。

## artifact identity と verdict

この evidence run の VST3 artifact は `ruviform_plugin_test_vst3.dll`、SHA-256 `369f73dbc87811147c2bb54803b7441a65516a4d8b4ba506078d48cce268dae6`、vendor `Ruviform Test`、version `0.0.0`。CLAP artifact は `ruviform_plugin_test_clap.dll`、SHA-256 `f8a66f8042ca5481f4be0fe144abcd3954bc6f4824e11e761c28ac5f4150209c`、vendor `Ruviform Test`、version `0.0.0`。path と SHA-256 はこの evidence run の使い捨て build artifact に属する値であり、証跡は machine-readable JSONL を正とする。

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
- `evidence/sv600/syn-ctl-doctor.json` と `evidence/sv600/syn-ctl-doctor-tcp.json` は、synvelis SHA `535327e2746b3fd56a8f8e752285b2232ae87102` で stdio/TCP doctor が `pass`・`real-window`・`gpui-windowed` だったことを示す。これらは同じ worktree 系列の既存 artifact だが、今回の gate run と同時の証跡ではない。したがって、ここから分かるのは interactive desktop の不在を一般論として前提できないことだけであり、今回の PD rows が real window に到達できたかどうかではない。PD rows が window/slot bind 以前に Unsupported で閉じるという判断は、doctor artifact ではなく row evidence 自身に基づく。
- PD-03〜PD-07 はこの lane の対象外で、いずれも既存 frozen definitions どおり Real OS/Real Plugin は NotRun のままである。
