---
id: "SPEC-sv28-ruviform-pin-4ad7e1e1"
type: "spec"
status: "approved"
title: "SV#28 Ruviform pin 4ad7e1e1 追従仕様"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  derives-from:
    - "docs/discovery/sv28-ruviform-pin-4ad7e1e1.md"
  implemented-by:
    - "docs/designs/sv28-ruviform-pin-4ad7e1e1.md"
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-4ad7e1e1.md"
---

`Cargo.lock` の Ruviform source 36 件を `4ad7e1e1bbadbac4c018fdd01689bf765eb5b491` に揃える。manifest、第三者依存の解決結果、製品 API の利用範囲は変更しない。

VST3/CLAP fixture の列挙件数は、それぞれ 8/7 件を厳密に照合する。既存の gain fixture ID、L0 の型付き拒否、L1 の PCM・状態・静的 binding の各判定は維持する。RFDP の動的再列挙、capability-aware binding、coordinated capture を製品には接続しない。

必須ローカル lane をすべて完走したときに限り採用候補とする。統合 CI、実 GUI・実 endpoint、他 Consumer の証跡は別の受入判定とする。
