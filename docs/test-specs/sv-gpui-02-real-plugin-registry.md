# 検証仕様: 明示 artifact path real plugin registry（sv#176 partial slice）

## 検証境界

この slice の検証は headless/static/build-link evidence である。real OS window、real child HWND、pixel/input/IME/popup、Native Dock Pass の証拠ではない。fixture artifact がない環境では artifact-dependent leg を `NotRun` とし、production 実装へ自動探索を持ち込まない。

## deterministic registry tests

対象: `crates/synvelis-app/tests/plugin_registry.rs` と `tests/common/plugin_registry.rs`。

| case | 期待 |
| --- | --- |
| `parses_explicit_format_path_specs` | `vst3=PATH|clap=PATH` を format/path へ分解する |
| `unsupported_format_is_typed_rejection` | `au` や format なし spec を `UnsupportedFormat` で拒否する |
| `missing_explicit_artifact_is_typed_rejection` | 不存在 path を `MissingArtifact` で拒否する |
| `invalid_binary_is_typed_load_rejection` | plugin binary でない file を upstream load error として `Load` に分類する |
| `vst3_fixture_records_descriptors_and_provenance` | rf#630 VST3 fixture の `test_gain`/`test_editor` descriptor、version、artifact SHA-256、adapter revision、format/path を記録する |
| `clap_fixture_records_descriptors_and_provenance` | CLAP fixture で同じ provenance を記録する |
| `duplicate_plugin_id_is_typed_rejection` | 同一 artifact の二重指定を `DuplicatePlugin` で拒否する |

fixture artifact がない場合は artifact-dependent test を `NotRun` 相当として終了する。test harness のみ dev-dependency target artifact を探し、production registry は探索しない。

## production same-instance probe

対象: `crates/synvelis-app/tests/plugin_dock_probe.rs` の `production_registry_*` legs。

目的は次の同一性を headless に固定することである。

1. explicit artifact を production registry で load/scan し、descriptor/provenance を得る。
2. scan した descriptor を production composition-owned host の L1 route として登録する（test-only runner 使用）。
3. project authoring が発行した `StablePluginInstanceId` が routing activation の live endpoint に対応する。
4. `syn.plugin_dock.open` が `SameInstancePluginEditorHost` 経由で same host endpoint に到達する。
5. L1 docked open は upstream 設計どおり typed `Unsupported` で停止する。

判定上重要なのは、wire error が `live host endpoint is unavailable` ではないことである。これは resolution が endpoint に到達したことを示す。`editor adapter ... unsupported` は defined refusal であり、失敗成功の読み替えや Native Dock Pass への昇格をしない。`test_editor`/`test_gain` の差は upstream verdict として記録する。

runner または fixture がない環境では leg を `NotRun` とする。runner path は test-only であり、production discovery rule ではない。

## canonical lane

この slice の正規検証は次である。`cargo` 直接実行は補助証拠と明記する。

- `mise run fmt-check`
- `mise run check synvelis-app`
- `mise run lint synvelis-app`
- `mise run test synvelis-app`
- `mise run check-app-native`
- `mise run lint-app-native`
- `mise run build-app-native`
- `mise run check-app-gpui`
- `mise run lint-app-gpui`
- `mise run test-app-gpui`
- `mise run check-app-uitest`
- `mise run lint-app-uitest`
- `mise run test-app-uitest`
- `mise run check-headless-deps`

real OS GUI、real dock、computer-use、real input、AU 実 GUI、市販 plugin は対象外なので、未実施は `NotRun` / `Deferred` と理由を記録する。
