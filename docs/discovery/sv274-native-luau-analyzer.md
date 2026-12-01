---
id: "DISC-sv274-native-luau-analyzer"
type: "discovery"
status: "resolved"
title: "SV274: native Luau analyzer 接続の調査"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
---

# Native Luau analyzer 接続の調査

出発点 `6fe19b05` の lock `f4d1334e` に、実 Luau.Analysis を呼ぶ
`ruviform_script_luau::LuauAnalyzer` がある。関連する依存は両 consumer に
既に存在する。CLI は既存の解析ポートと registry を使っているが、登録する
`LuauPortAnalyzer` は構文・型を直接解析していない。

実 CLI に接続すると、live registry から生成した定義が native のロード時に
拒否された。生成器は常設の `SynvelisProjectId` を出力した後、
`ResourceKind::Project` を参照するスキーマ・対象のために同じ alias を
再出力していた。常設 alias を一度だけ宣言し、両方から参照する。

最終検証の前に main が `6a214985`（lock `4ad7e1e1`）へ進んだ。両 upstream
revision の `ruviform-script` と `ruviform-script-luau` に差分はなく、
この変更で依存を追加・再解決しない。
