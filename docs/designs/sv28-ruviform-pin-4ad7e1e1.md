---
id: "DESIGN-sv28-ruviform-pin-4ad7e1e1"
type: "design"
status: "approved"
title: "SV#28 Ruviform pin 4ad7e1e1 適応設計"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  implements:
    - "docs/specs/sv28-ruviform-pin-4ad7e1e1.md"
  verified-by:
    - "docs/test-specs/sv28-ruviform-pin-4ad7e1e1.md"
  references:
    - "evidence/sv28/sv28-ruviform-pin-4ad7e1e1-rollback.md"
---

`cargo update -p ruviform-media-core --precise <SHA>` の生成差分だけを lockfile に採用する。UI vendor と frontend manifest は解決済み SHA から再生成し、追跡しない。

ABI fixture の件数は L0 oracle の既存の等値比較で判定する。L1 は対象クラスを名前で選ぶため、RFDP の追加を理由に選択条件や process oracle を変更しない。wire v13 のための互換モードは設けず、host・runner・fixture を同一 lockfile からビルドする。

実行時の互換性を確認できない場合は、ローカルの失敗とインフラ起因の未実施を分けて採用を保留する。
