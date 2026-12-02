# 設計: 明示 artifact path による real plugin registry（sv#176 partial slice）

## 目的と非対象

この slice は、`synvelis-native` の production composition が常に空 registry を使う状態を、呼び出し側が明示した VST3/CLAP artifact だけを load/scan する registry へ置き換える。目的は descriptor/provenance を正確に記録し、composition-owned `PluginHost` と既存 `SameInstancePluginEditorHost` の接続を固定することである。

次は対象外である。system-wide scanner、既定ディレクトリ走査、cache、plugin browser、trust policy、Mixer UX、real OS window、real child HWND、PD-01〜07、L1 docked/reparent、AU 実 load、市販 plugin 受入、TIM-03/TIM-04 evidence の claim。

## 入力 interface

production process boundary は環境変数 `SYNVELIS_PLUGIN_ARTIFACTS` を読む。形式は `|` 区切りの `vst3=PATH` / `clap=PATH` である。

- 未設定または空: 従来どおり空 registry。plugin-bound processor は typed `PluginUnavailable` に fail-closed する。
- 1 件でも不正: startup を exit code 3 で拒否する。成功分だけを silent skip しない。spec は project dir の有無より先に検証する。
- 環境変数が Unicode として解釈できない場合は lossy conversion せず `InvalidSpecEncoding` で拒否する。
- path の存在確認以外の探索をしない。target ディレクトリ、fixture 名、環境既定値を production から参照しない。
- format は caller が宣言する。`au` を含む未対応 format は `UnsupportedFormat` で拒否し、AU の実 load を主張しない。

CLI 引数ではなく環境変数を選んだ理由は、既存の `SYNVELIS_PROJECT_DIR` など process boundary pattern と同じ最小経路であり、logging flag parser や UI boot 契約を変更しないためである。複数 path を扱う必要だけを満たし、設定ファイルや永続化仕様には踏み込まない。

## registry の責務

`crates/synvelis-app/src/plugin_registry.rs` の `ExplicitPluginRegistry` は次だけを行う。

1. 明示 artifact が file として存在することを確認する。
2. upstream `Vst3Library::load` / `ClapLibrary::load` に load/scan を委譲する。
3. upstream が返す descriptor、adapter revision、artifact identity（測定された SHA-256 等）を `PluginRegistryEntry` に記録する。
4. descriptor id の重複を `DuplicatePlugin` として拒否する。
5. factory を `ProductPlugin` へ変換し、composition-owned `PluginHost` へ渡す。

Synvelis 側で descriptor scan、ABI bridge、artifact hash の再実装はしない。upstream が provenance を返さない場合は `None` / `Unsupported` 相当のままにし、値を捏造しない。

## ownership / lifetime

upstream factory は load 元 library を shared ownership で保持する。registry は factory を `PluginHostProcessors` 経由で composition-owned `PluginHost` へ move するため、library/factory の lifetime は host/instance より短くならない。並行する別 host、別 resolver、第二の scan catalog は作らない。

## 失敗分類

`PluginRegistryError` は次の typed failure を持つ。

- `InvalidSpecEncoding`: process boundary の環境変数値が Unicode として解釈できない。
- `UnsupportedFormat`: spec 形または format が未対応。空の `|` 区画は無視し、実入力の区画だけを検証する。
- `MissingArtifact`: 明示 path が存在しない、または file ではない。
- `Load`: upstream host bridge の load/scan が失敗。
- `EmptyScan`: load は成功したが registerable descriptor が 0 件。
- `DuplicatePlugin`: 同一 plugin id の重複。

これらは panic、silent skip、偽 success にしない。production startup は explicit input が不正なら起動を拒否する。

## L0/L1 と editor host 境界

現行 pin `c6d87d19` の upstream VST3/CLAP in-process factory は `create_sendable()` を公開しない。このため L0 in-process instance から production routing が要求する `Send` endpoint は作れず、endpoint preparation は upstream の typed `EndpointUnavailable` に fail-closed する。これは本 slice で隠さない。

headless probe では、同じ explicit artifact から registry が得た descriptor/provenanceを記録し、test-only L1 runner を使って production composition-owned host 上に L1 route を登録する。これにより `StablePluginInstanceId` → project/routing identity → published generation endpoint → same composition-owned host endpoint → editor session open attempt を検証する。runner path は test harness の入力であり、production registry の discovery rule ではない。

L1 docked/reparent は upstream 設計上 `Unsupported` のままである。probe が docked open attempt を行うのは、same-instance resolution が endpoint に到達したことを defined refusal で証明するためであり、Native Dock Pass ではない。test_editor/test_gain の capability 差や upstream verdict を成功に読み替えない。

## 既存契約への影響

`SameInstancePluginEditorHost`、PluginDock の lease redemption/session state machine/NativeSlotProjection、engine 領域には変更を加えない。`composition.rs`/`plugin_dock.rs`/`ui_ops.rs` の既存 seam をそのまま利用し、変更は `synvelis-native` が explicit registry を composition へ渡す経路に限定する。
