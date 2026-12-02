# 仕様: 明示 artifact path real plugin registry（sv#176 partial slice）

## 用語

- explicit artifact: 呼び出し側が format と path を明示した VST3/CLAP plugin binary。
- registry: `ExplicitPluginRegistry`。scan 結果と provenance を記録し、factory を composition へ引き渡す。
- composition-owned host: `compose_routing_engine*` が作る唯一の `PluginHost`。editor resolution もこの host を使う。

## 必須要件

1. `crates/synvelis-app/src/plugin_registry.rs` は explicit artifact だけを入力にする。system-wide scan、既定ディレクトリ走査、cache、browser、trust policy、暗黙 fixture discovery を実装しない。
2. VST3/CLAP の load/scan は upstream `Vst3Library` / `ClapLibrary` host bridge を使う。Synvelis 側で ABI bridge や descriptor scan を再実装しない。
3. provenance は format、artifact path、descriptor identity、version、upstream artifact identity/adapter revision を含む。upstream が提供しない値は `None` / `Unsupported` 相当とし、捏造しない。
4. missing artifact、load/scan failure、empty scan、duplicate plugin id、unsupported format は typed error で fail-closed とする。panic、silent skip、偽 success を禁止する。
5. registry の factory は composition-owned `PluginHost` に登録する。並行する別 host、別 resolver、第二の source of truth を作らない。
6. `synvelis-native` は `SYNVELIS_PLUGIN_ARTIFACTS` を process boundaryで解釈する。未設定なら空 registry、設定が不正なら startup failure とする。
7. `SameInstancePluginEditorHost` の責務を維持する。unknown/stale/foreign/generation-retired instance は fail-closed のままとする。
8. L1 docked/reparent は upstream 設計上 `Unsupported` のままとする。defined refusal を失敗や Native Dock Pass に読み替えない。

## production interface

`SYNVELIS_PLUGIN_ARTIFACTS` の文法は次とする。

```text
SYNVELIS_PLUGIN_ARTIFACTS=vst3=C:\plugins\example.vst3|clap=/plugins/example.clap
```

- 区切り: `|`
- 各要素: `vst3=PATH` または `clap=PATH`
- 空白は要素前後でのみ無視する
- 環境変数値が Unicode として解釈できない場合は `InvalidSpecEncoding`
- 未対応 format または `=` なしは `UnsupportedFormat`

環境変数を選ぶのはこの slice の最小 process boundary であり、永続化や GUI 設定仕様は今後の broader production host/control plane に委譲する。

## capability の正直な分類

現行 upstream pin では VST3/CLAP in-process factory に `create_sendable()` がない。したがって L0 registration は descriptor/provenance と host scan の production 接続を提供するが、real ABI endpoint が必要な routing activation は upstream の typed endpoint refusal に fail-closed し得る。この refusal を fake success にしない。

L1 out-of-process は endpoint を提供できるが、production 用の generic runner 契約はこの slice の対象外である。test-only runner を使った headless evidence は same-instance wiring の証明であって、production runner 提供や Native Dock Pass の証明ではない。

## 非対象

real OS GUI、PD-01〜07、pixel/input/IME/popup、child HWND、AU 実 load/実 GUI、市販 plugin、system-wide scanner/cache/browser/trust policy、Mixer 実 insert/open UX、L1 docked/reparent を可能にする upstream 契約拡張、TIM-03/TIM-04 evidence claim、docs index 更新。
