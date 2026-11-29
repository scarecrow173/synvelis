---
id: "SPEC-tm03Sr127DynMatrix"
type: "spec"
status: "approved"
title: "TIM-03 dynamic tempo edit matrix"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/127"]
---

# TIM-03 dynamic tempo edit matrix

テンポマップの committed revision、project PPQN、tempo event edit が live production plan へ反映されるとき、プラグインへ届く musical transport と既存 event plan が古い source・混ざった source・誤った generation で配信されてはならない。本仕様は Issue #127 の partial slice `tim03-dynamic-tempo-edit-matrix-headless-s1` に限る。

## 受入条件

- window 100/128/256 frames と event offset 0/1/100/last に対し、dynamic refresh 後の parameter/MIDI event が正しい frame offset・順序・payload で 1 回だけ届く。window=100/offset=100 は次 block head と区別し、clamp しない。
- stopped/paused/playing、edit position が current position の前・一致・後、seek target 前後、loop region 前・内・後の代表行列で、新しいプロジェクト source が plan に反映される。stopped/paused では musical transport を捏造せず、再開後の観測で判定する。
- refresh は event position、payload、source sequence、任意の transport-generation binding、staged MIDI を保持し、`Play` を発行しない。
- transport-generation binding を持つ event は seek 後に誤配信されない。wrong delivery count は 0 とする。
- 連続 edit、undo、redo、undo 後の分岐 edit では revision 番号ではなく snapshot identity で現在性を判定する。同一 revision に再利用された異なる内容を変更なしとみなさない。
- PPQN 480→960 の exact reprojection は PPQN 960 を endpoint まで届ける。PPQN mismatch は typed unavailable/fail-closed とし、固定 960 fallback を出さない。
- tempo remove/update は production `ProjectOp` で表現できない限り Unsupported として行列へ明示し、test-only mutation で positive にしない。

## 対象外

real CLAP/VST3 ABI、app L1 artifact lane、GUI-L2、EXT-L3、production interior command seam、TIM-04 state/fault/crash、PC-C4 typed reject、3OS/MSRV/CI 最終受入、ruviform pin bump、広範な routing/transport redesign。loop wrap の physical-call matrix は既存 TIM-03 frame/boundary evidence の責務であり、本仕様では loop region に対する編集位置関係に限定する。

## 検証境界

Runtime Verification の canonical lane は `mise run test synvelis-player` を含む package lane とする。targeted test の stdout から得る JSONL は補助証拠であり、real ABI/GUI/EXT-L3 pass に昇格しない。Formal Verification は NotApplicable。詳細は[テスト仕様](../test-specs/tim-03-dynamic-tempo-matrix.md)、実測は[検証記録](../../evidence/sv127/dynamic-tempo-matrix-verification.md)に記録する。
