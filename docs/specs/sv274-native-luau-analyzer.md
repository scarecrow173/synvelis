---
id: "SPEC-sv274-native-luau-analyzer"
type: "spec"
status: "approved"
title: "SV274: native Luau analyzer の CLI 契約"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
---

# Native Luau analyzer の CLI 契約

- N1: `.luau` は同梱の Luau.Analysis で解析し、live registry 由来の型定義を使う。構文・型・未知名の診断は `completed` の結果データとする。
- N2: カーソル指定時のみ補完を有効にする。位置は UTF-8 のバイト単位とし、診断と候補は解析結果が返す revision を持つ。復元できない補完の種別は `Other` とする。
- N3: 必須項目の欠落、定義の変更、対応しない契約版や能力は型付きエラーとする。部分的な定義ロードの結果を再利用せず、native 失敗をフォールバックで補わない。
- N4: Hidden/Retired/Disabled/非対応版の機能は生成定義に含めない。解析結果は実行権限、Grant、Project truth のいずれも変更しない。
- N5: `.rhai` と `.lua` は未対応、Workflow YAML・不明な拡張子・非 UTF-8・不正カーソルは無効入力とする。`script run` は引き続き受け付けない。

この仕様は headless consumer に限る。Editor の表示、非同期更新、本番 OS の GUI・配布は受入範囲に含めない。
