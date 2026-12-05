---
id: "DESIGN-Sv274NativeAnalyzerComposition01"
type: "design"
status: "approved"
title: "sv274-native-analyzer-composition — design"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements:
    - "docs/specs/sv274-native-analyzer-composition.md"
---

# sv274-native-analyzer-composition — design

## 責務境界

- `synvelis-workspace::script_editor::ScriptEditorAuthority` は document への
  definition injection、API verdict row 投影、analyze dispatch の consumer seam
  を持つ。analyzer construction は持たない。
- `synvelis-automation::AnalyzerRegistry` は language / wanted capability /
  analyzer contract version を解決する単一 authority とする。app composition に
  `Unavailable` / `Unsupported` / `VersionMismatch` の判定を複製しない。
- `synvelis-script-luau::LuauAnalyzer` は Ruviform/native Luau.Analysis の
  anti-corruption adapter で、ABI/schema version check、diagnostic/completion
  mapping、typed error mapping、provenance を担う。
- `synvelis-automation::discovery` は live discovery gateway の fixed engine
  assembly と snapshot -> canonical surface -> model -> bindings capture を所有する。
  `compose_discovery_gateway` / `capture_run_artifacts` は CLI boot が consume
  し、app が必要とする script/API model truth だけを返す
  `capture_discovery_script_model` は durable session store を開かず、gateway/session
  composition handle を返さない。CLI `host` には session store 開始と session lifecycle だけが残り、
  truth assembly の第二 owner は置かない。
- `synvelis-app::composition` は上記の truth model、registry、native adapterを
  production `ScriptEditorAuthority` に束ねる所有者とする。`script_editor.rs` の
  projection/read model には analyzer construction を入れない。

## 選択した境界と却下した境界

選択: app は `synvelis-automation` の narrow discovery truth API と
`synvelis-script-luau` に依存する。`synvelis-cli` への production dependency
は持たない。analyzer dispatch は direct adapter ではなく
`AnalyzerRegistry::analyze_described` を通す。

理由:

- direct adapter 接続だと language/capability/contract-version resolution を app
  側へ再実装するか、resolution を bypass する。registry 経由が責務上自然である。
- CLI boot の engine assembly を app へコピーすると、同じ production truth の
  第二実装になる。かといって GUI app から CLI adapter crate へ依存するのは layer
  violation なので、fixed engine assembly と capture pipeline を MOVE で
  `synvelis-automation` へ集約した。CLI は同じ API を consume する consumer に留める。
- fixed discovery composition は空 project oracle の concrete aggregate type を必要と
  するため、`synvelis-automation -> synvelis-project` の内部 edge を追加した。
  これは type composition のための最小 edge であり、project write/store ownership は
  automation へ移さない。
- fixture snapshot、hand-written surface、空 model は production truth ではない
  ため採用しない。

却下: `LuauPortAnalyzer`、test fixture closure、external luau-lsp、外部 process
fallback。いずれも実 native analyzer provenance を満たさない。

## Coordinator 判断の経緯と最終配置

初回 round では truth source owner について Coordinator へ質問したが、回答 mail は
delivery failure で届かず、Coordinator 停止の status mail に従って「重複実装を
作らない」保守的判断として `synvelis-cli::host` の capture seam を使った。その
結果の `synvelis-app -> synvelis-cli` production dependency は PR #869 Completion
Gate で明示的に拒否された。needs-fix round では Coordinator の option A に従い、
truth assembly ownership を `synvelis-automation` production API へ MOVE した。
最終配置に app -> CLI dependency と layering 残件は存在しない。

## runtime 失敗と composition defect

- discovery gateway composition、registry capture、canonical surface/model 生成、
  fixed Luau registration の失敗は product truth が成立しない composition defect
  なので `compose_app` は exit code 3 で fail-closed する。
- `LuauAnalyzer::connect(true)` の失敗だけは analyzer availability の問題であり、
  runtime boot 失敗と同一ではない。closure は元の typed `AnalyzerError` を返し、
  document status 側の既存 `Unavailable`/`Rejected` 語彙に写像される。
- registry/model runtime update path は導入しない。type definitions は authority
  構築時の model/stub snapshot に pin され、同一 analyzer instance で digest drift
  を silent reuse しない。更新経路は残件。
