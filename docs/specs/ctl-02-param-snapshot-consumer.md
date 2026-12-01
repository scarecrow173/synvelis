---
id: "SPEC-4NKf3XN1oZEBspw2ux67kM"
type: "spec"
status: "proposed"
title: "CTL-02 パラメータ snapshot 消費基盤"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
---

# CTL-02 パラメータ snapshot 消費基盤

## Issue 全体の受入条件（転記）

- [ ] Fader/Send/Pan/Mute/SoloのGUI/Automation/Save/Undoで1 Stable Parameter正本、値の重複保存なし。Send作成失敗時Targetだけ孤立せず、正当な1 Undo。
- [ ] 新旧Graph/Plugin能力/FrameBase/Clock間で古いRaw ParamIDが再使用されても誤対象配送ゼロ、Pending/Blocked/Observed表示分離。
- [ ] Channel mismatchは承認待ち、未承認でDSP変換なし。Host/Plugin/Realtime/Offline/2WindowとAudioLens非回帰。

## この slice の受入条件

- 実インスタンスの host snapshot を production の列挙の正本とする。VST3・CLAP の `test_gain` で ID、名前、flags、値域、既定値、世代、revision を照合する。
- readonly、未知 ID、削除済み ID、旧 capability generation の拒否理由を区別する。拒否した値は plan に登録しない。現在の token は意図したインスタンスにだけ配信される。
- 同一レイアウトの query と明示的再走査を区別する。ABI の lifecycle 制約で走査できない場合は、失敗の種類と既存 snapshot が維持されたかを記録する。

## 非対象

AC2 の一部であり、Issue 全体の受入ではない。production の post-attach 動的変更、全負例の PCM、GUI・2Window、Realtime/Offline parity、AudioLens、独立 oracle、3OS CI、output Reported は別の検証とする。
