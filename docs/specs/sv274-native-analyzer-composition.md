---
id: "SPEC-Sv274NativeAnalyzerComposition01"
type: "spec"
status: "approved"
title: "sv274-native-analyzer-composition — production native Luau analyzer injection"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements: []
  depends-on:
    - "docs/test-specs/sv-script-04-script-editor.md"
  derived-by:
    - "docs/designs/sv274-native-analyzer-composition.md"
    - "docs/test-specs/sv274-native-analyzer-composition.md"
  verified-by:
    - "docs/test-specs/sv274-native-analyzer-composition.md"
---

# sv274-native-analyzer-composition — production native Luau analyzer injection

## 目的

`synvelis-native` の production composition root から、test fixture でも
port-level fallback でもない実 `synvelis-script-luau::LuauAnalyzer` を
`ScriptEditorAuthority` として注入する。型定義と public API verdict rows は
live Capability Registry から canonical surface/model 生成で得た同一 truth に
pin する。

本 slice は analyzer composition のみを前進させる。実 Editor widget、IME、
Focus、Undo、DPI、pixel/golden、実 OS GUI gate、Script VM 実行権限、Grant、
project truth は範囲外であり、Issue #274 は OPEN 継続である。

## diagnostic-first baseline

着手時の `origin/main` は `4b9e28ec5b98591f3e8f72ec367afb81b4e7d4d1` で、
作業 branch の base と一致した。確認した残件は次のとおり。

- PR #861 の GPUI semantic scenario は merge 済みで、NR-06 は
  GpuiSimulated semantic Pass。
- `scenario_gpui.rs` / `sv274_script_editor_wiring.rs` は test-local fake
  authority を注入していた。
- `SynvelisApp` に optional authority seam は存在したが、
  `src/bin/synvelis-native.rs` の `compose_app` は authority を注入していなかった。
- `ui_ops.rs` は authority を open/analyze path へ通す済みで、不足は production
  injection と live registry truth source だった。

## In Scope

- production composition が使う `compose_script_editor_authority` を
  `synvelis-app::composition` に置く。
- `synvelis-automation` の production discovery API に、durable session store
  を開かない live registry -> canonical surface -> model capture を集約し、
  CLI boot と native app が同じ truth assembly を共有する。app consumer は
  `capture_discovery_script_model` だけを使い、gateway/session composition handle を受け取らない。
- completion capability を有効化した実 native Luau analyzer を
  `AnalyzerRegistry` へ登録し、`analyze_described` で dispatch する。
- registry capture/model 生成/fixed registry 登録の失敗は composition defect とし、
  native binary startup は exit code 3 で fail-closed する。
- analyzer connect 自体の失敗は runtime 起動可否と混同せず、typed analyzer error
  を返す authority として表す。
- `sv274_native_analyzer_composition` regression test で provenance、live public
  API completion、type diagnostic、revision echo、未登録言語 typed unavailable を
  pin する。

## Out of Scope

- 実 Editor widget、IME、Focus、Undo、DPI、pixel/golden、real OS GUI gate。
- Script VM 実行、実行権限、Grant、project truth。
- registry/model の runtime update path。今回の model/type definitions は
  composition-time snapshot に pin する。
- 外部 `luau-lsp` 常駐、外部 analyzer process、port-level deterministic fallback。
- docs index の編集・再生成。

## 受入条件

1. production `compose_app` が app を `NativeShell` へ封じる前に authority を注入する。
2. analyzer provenance が `fixture`/`synvelis-luau-port` ではなく実 native analyzer
   (`luau-analysis` + synvelis adapter version) である。
3. completion request に対し live public API model 由来の generated function が返り、
   invocable public rows と一致する。Hidden/non-invocable は generated completion に出ない。
4. type diagnostic と source revision echo が native analyzer 経由で返る。
5. 未登録言語は runtime 起動可否と独立に typed `Unavailable` となる。
6. headless fake authority tests、GPUI semantic scenario、CLI native analyzer lane を
   回帰させない。
