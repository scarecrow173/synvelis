---
id: "DISC-sv28-ruviform-pin-4ad7e1e1"
type: "discovery"
status: "resolved"
title: "SV#28 Ruviform pin 4ad7e1e1 差分調査"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/28"
  derived-by:
    - "docs/specs/sv28-ruviform-pin-4ad7e1e1.md"
  references:
    - "evidence/sv28/sv28-ruviform-pin-4ad7e1e1-diff-review.md"
    - "evidence/sv28/sv28-ruviform-pin-4ad7e1e1-pin-lock.md"
---

Ruviform の候補 `4ad7e1e1` までの 9 commits を調べた。Synvelis の依存木と交差する変更は Plugin Host のプロトコル、bridge のパラメーター検証、ABI fixture の列挙面にある。`ui/` の TypeScript と Cargo manifest、上流の lockfile に差分はない。

wire v13 は host と runner の組合せで検証する。RFDP は fixture の公開クラスを増やすため、既存 gain fixture の選択と ABI oracle を別に確認する。capture と xrun の上流証跡は実行条件が異なり、Synvelis の受入判定には用いない。
