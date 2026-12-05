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

- `crates/synvelis-automation/src/discovery.rs` に、discovery gateway の fixed
  engine assembly、shared headless helper、live registry -> canonical surface ->
  model -> bindings capture を MOVE した。`compose_discovery_gateway` /
  `capture_run_artifacts` は CLI boot が consume し、app 向けには gateway/session
  types を返さない `capture_discovery_script_model` を公開する。capture API は
  durable session store を開かない。
- `crates/synvelis-cli/src/host.rs` の `boot_discovery` は automation の
  `compose_discovery_gateway` / `capture_run_artifacts` を consume する。session
  store 開始と session lifecycle は CLI に残し、capture seam と混ぜない。CLI 側に
  truth assembly の第二 owner/第二実装は残さない。
- `crates/synvelis-app/src/composition.rs` に
  `compose_script_editor_authority` を追加した。`synvelis-automation` の
  `capture_discovery_script_model` が返す live registry capture 済み model から
  `LuauStub`/`DefinitionInjection` と API rows を `ScriptEditorAuthority::new`
  に一元生成させ、`LuauAnalyzer::connect(true)` を `AnalyzerRegistry` へ登録して
  `analyze_described` dispatch に接続する。
- analyzer connect failure は closure 内で typed `AnalyzerError` を返す。
  discovery/registration/model failure は `ScriptEditorCompositionError` とし、
  `synvelis-native` startup は exit code 3 で fail-closed する。
- `crates/synvelis-app/src/bin/synvelis-native.rs` の `compose_app` は app を
  `NativeShell::new` へ封じる前に authority を注入する。通常 entry path と
  `rvf.uitest.v1` path が同じ `compose_app` を使うため、両方に同じ wiring が入る。
- 最終 dependency edge では、`synvelis-app` は `synvelis-automation` と
  `synvelis-script-luau` に依存し、`synvelis-cli` production dependency は持たない。
  fixed discovery composition が concrete empty project oracle を組み立てるため
  `synvelis-automation -> synvelis-project` の内部 edge を追加した。`Cargo.lock`
  差分はこれらの内部 edge 解決のみで、外部依存追加・更新や ruviform pin 更新はない。

## regression test

`crates/synvelis-app/tests/sv274_native_analyzer_composition.rs` に加えて、
relocation の owner boundary を pin する
`crates/synvelis-automation/tests/discovery.rs` を新設した。

- production helper を直接呼び、test-local wiring を再実装しない。
- `luau-analysis` + `synvelis-adapter/...` provenance、live public invocable API
  generated completion の完全一致、completion/type diagnostic revision echo、
  Rhai typed unavailable を pin する。
- completion kind は native analyzer では generated definitions も Luau binding
  として返るため、test は `generated-function` 固定ではなく `synvelis*` label
  集合を API rows と比較する。
- automation test は public API 経由で fixed gateway composition の live captureが
  canonical surface/model/bindings を決定的に生成し、app 向け narrow model captureが
  同じ model truth を返すことを pin する。test は gateway wiring を再実装しない。

## 既存 test との分離

`scenario_gpui.rs` / `sv274_script_editor_wiring.rs` の fake authority は test-only
fixture として残し、本 slice の production real analyzer evidence には混ぜない。
`compose_script_editor_authority` は headless library composition であり、GUI type を
common ViewSpec/read model へ漏らさない。
