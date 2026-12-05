---
id: "IMPL-Sv274NativeAnalyzerCompositionIr01"
type: "impl"
status: "approved"
title: "sv274-native-analyzer-composition — implementation record"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements:
    - "docs/specs/sv274-native-analyzer-composition.md"
---

# sv274-native-analyzer-composition — implementation record

## 実装

- `crates/synvelis-cli/src/host.rs` に、discovery gateway の engine assemblyを
  `compose_discovery_gateway` へ集約し、durable session store を開かない public
  capture seam `capture_discovery_script_stack` を追加した。`boot_discovery` は
  同じ helper を使うため、CLI boot と capture-only host で engine assembly を
  複製していない。
- `crates/synvelis-app/src/composition.rs` に
  `compose_script_editor_authority` を追加した。live registry capture 済み model
  から `LuauStub`/`DefinitionInjection` と API rows を `ScriptEditorAuthority::new`
  に一元生成させ、`LuauAnalyzer::connect(true)` を `AnalyzerRegistry` へ登録して
  `analyze_described` dispatch に接続する。
- analyzer connect failure は closure 内で typed `AnalyzerError` を返す。
  discovery/registration/model failure は `ScriptEditorCompositionError` とし、
  `synvelis-native` startup は exit code 3 で fail-closed する。
- `crates/synvelis-app/src/bin/synvelis-native.rs` の `compose_app` は app を
  `NativeShell::new` へ封じる前に authority を注入する。通常 entry path と
  `rvf.uitest.v1` path が同じ `compose_app` を使うため、両方に同じ wiring が入る。
- `crates/synvelis-app/Cargo.toml` に `synvelis-automation`、`synvelis-cli`、
  `synvelis-script-luau` の内部 dependency edge を追加した。`Cargo.lock` 差分は
  synvelis-app dependency list の 3 edge のみで、外部依存追加・更新や ruviform pin
  更新はない。

## regression test

`crates/synvelis-app/tests/sv274_native_analyzer_composition.rs` を新設した。

- production helper を直接呼び、test-local wiring を再実装しない。
- `luau-analysis` + `synvelis-adapter/...` provenance、live public invocable API
  generated completion の完全一致、completion/type diagnostic revision echo、
  Rhai typed unavailable を pin する。
- completion kind は native analyzer では generated definitions も Luau binding
  として返るため、test は `generated-function` 固定ではなく `synvelis*` label
  集合を API rows と比較する。

## 既存 test との分離

`scenario_gpui.rs` / `sv274_script_editor_wiring.rs` の fake authority は test-only
fixture として残し、本 slice の production real analyzer evidence には混ぜない。
`compose_script_editor_authority` は headless library composition であり、GUI type を
common ViewSpec/read model へ漏らさない。
