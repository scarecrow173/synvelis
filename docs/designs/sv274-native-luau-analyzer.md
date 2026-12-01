---
id: "DESIGN-sv274-native-luau-analyzer"
type: "design"
status: "approved"
title: "SV274: native analyzer の契約変換と定義寿命"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  implements:
    - "docs/specs/sv274-native-luau-analyzer.md"
---

# 契約変換と型定義の寿命

変換は `synvelis-script-luau::LuauAnalyzer` に置く。CLI は
`boot_discovery` → `LuauStub` → `DefinitionInjection` → registry →
`analyze_with_injection` → revision 照合 → `CliEnvelope` の順序を維持する。
解析は Gateway request や `host::handle` を呼ばない。

| 入出力 | 変換・拒否条件 |
| --- | --- |
| Descriptor | RF 契約・source/definition schema v1 を照合し、独立した mirror v1 を公開する。CLI の registry が mirror 版を照合する。ID は `luau-analysis`、実装版は `synvelis-adapter/<版>;<shim版>+luau<版>`。 |
| Request | 言語の一致・能力・カーソルを検証する。UTF-8 byte offset から `\n` 区切りの行と byte column を計算し、CR は単独の改行として扱わない。 |
| Diagnostic | locked shim の `parse` は `Syntax`、Luau 0.740 の型エラー番号（1000–1066、構文用 1014 を除く）は `Type`、その他の既存 code は `Other`。code や range の欠落は `Internal`。 |
| Completion | neutral `Field`/`Text`/`Keyword` は shim の property/binding/keyword、それ以外は `Other`。縮退した由来を推定しない。置換範囲が欠ければ `Internal`。 |
| Result / error | revision は upstream 結果から各項目に写す。対応する型付きエラーを保持し、対応不能な型は `Internal`。registry 未登録と native 接続失敗は別経路。 |

型定義は初回ロード時の package 名と完全な本文をインスタンスに固定する。
upstream は package を unload できないため、追加・削除・本文変更には
`InvalidRequest` を返し、再接続を求める。初回の途中でロードに失敗した場合も
インスタンスを再利用しない。本文の比較は package の並び順に依存しない。

`LuauStub` の model/stub digest は CLI の注入 provenance として残す。
mirror が upstream へ渡せる定義情報は package 名と本文だけなので、RF の
`ScriptSource::new` で本文の digest を計算し、インスタンスに固定した定義
snapshot に専用の revision 1 を付ける。解析する本文の revision は流用しない。
native 型は `Send`/`Sync` ではなく、接続から解析まで同一スレッドで行う。
upstream が返す owner-thread 違反は `InvalidRequest` として伝える。
