---
id: "PLN-pcC4ClipInputRtAlloc01"
type: "plan"
status: "approved"
title: "PC-C4 clip input RT allocation diagnosis and measurement boundary plan"
created: "2026-11-30"
updated: "2026-11-30"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/101"
  implements:
    - "docs/specs/pc-c4-clip-input-rt-alloc.md"
  implemented-by:
    - "docs/impl/ir/pc-c4-clip-input-rt-alloc.md"
  depends-on:
    - "docs/designs/pc-c4-clip-input-rt-alloc.md"
---

# PC-C4 clip input RT allocation 診断・測定境界 計画

## 実施順

1. 最新 `origin/main` から `fix/101-clip-input-rt-alloc` を作成し、ruviform pin `36867defc8db395768ddf397bfe746466dcb8542` を据え置く。
2. `ClipPlayer` / prefetch producer / routing driver の責務境界を読み、低レイヤ RT regression を先に作って allocation を再現する。
3. allocation layer が synvelis `ClipPlayer` と確定したため、`Vec<&mut [f32]>` 生成を inline fixed-capacity view array に置き換える。
4. `pc_c4_l1_rt_contract` に constant stereo import + clip placement を追加し、non-RT producer/decode を測定窓外に明示した clip-fed measurement boundary を導入する。
5. docs chain/evidence を整備し、canonical mise lanes を実行する。
6. `Refs #101` の日本語 PR を作成し、Issue close keyword を使わない。

## 後続へ残すもの

offline parity、read-only/dynamic removal、GUI、cross-consumer、loop/seek matrix、ruviform pin bump、ruviform 側変更、docs index 同期。producer/decode 側の allocation は upstream non-RT contract の範囲であり、この slice では RT consumer contract の対象にしない。
