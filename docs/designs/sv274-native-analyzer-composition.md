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
- `synvelis-cli::host` は従来から live discovery gateway の engine assembly と
  snapshot -> canonical surface -> model -> bindings capture を所有していた。
  本 slice では durable session store を開かない
  `capture_discovery_script_stack` を narrow seam として公開し、CLI boot と
  native app が同じ truth assembly を共有する。
- `synvelis-app::composition` は上記の truth model、registry、native adapterを
  production `ScriptEditorAuthority` に束ねる所有者とする。`script_editor.rs` の
  projection/read model には analyzer construction を入れない。

## 選択した境界と却下した境界

選択: app は `synvelis-automation`、`synvelis-script-luau`、および
`synvelis-cli` の capture seam に依存する。analyzer dispatch は direct adapter
ではなく `AnalyzerRegistry::analyze_described` を通す。

理由:

- direct adapter 接続だと language/capability/contract-version resolution を app
  側へ再実装するか、resolution を bypass する。registry 経由が責務上自然である。
- CLI boot の engine assembly を app や automation へコピーすると、同じ production
  truth の第二実装になる。これを避けるため、既存所有者である `synvelis-cli::host`
  に session lifecycle を含まない capture seam を分離した。
- fixture snapshot、hand-written surface、空 model は production truth ではない
  ため採用しない。

却下: `LuauPortAnalyzer`、test fixture closure、external luau-lsp、外部 process
fallback。いずれも実 native analyzer provenance を満たさない。

## Coordinator 判断不能時の決定

truth source の owner について Coordinator に質問したが、Coordinator は回答なく
停止した。このため本 slice では「重複実装を作らない」ことを最優先の保守的判断とし、
既存の production owner である `synvelis-cli::host` に narrow capture seam を追加する
範囲外変更を選択した。`synvelis-app -> synvelis-cli` は GUI app から CLI crate への
依存に見える layering 上の残件であり、恒久的な最終配置としては shared composition
crate/gateway 側への移動を Coordinator 統合時に再評価する。ただし本 slice で fixture
や copy を導入するより、単一 truth implementation を保つことを優先した。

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
