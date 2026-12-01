---
id: "IR-sv274-native-luau-analyzer"
type: "impl"
status: "approved"
title: "SV274: native Luau analyzer の実装記録"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements:
    - "docs/specs/sv274-native-luau-analyzer.md"
---

# Native Luau analyzer の実装記録

- `synvelis-script-luau` は mirror の `ScriptAnalyzer` を実装し、native の型と所有スレッドを adapter 内に留める。
- `synvelis-cli` は `.luau` のときだけ native analyzer を登録する。`.rhai` は空の registry で `Unavailable` とし、native 初期化には依存させない。
- `synvelis-script` の生成器で、常設の `SynvelisProjectId` と Project 対象が使う alias を共通化した。型名・ID の意味・wire は変更していない。
- `LuauPortAnalyzer` の既存利用箇所、Editor composition、GUI fixture、実 OS の受入は変更していない。

検証結果は [証跡台帳](../../../evidence/sv274/issue-274-native-luau-analyzer-ledger.md) を参照。
