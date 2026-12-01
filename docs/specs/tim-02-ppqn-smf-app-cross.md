---
id: "SPEC-Tim02PpqnSmfAppCross01"
type: "spec"
status: "implemented"
title: "TIM-02 PPQN × SMF app cross-chain"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/126"
---

# TIM-02 PPQN × SMF app cross-chain

SMF を読み込んだプロジェクトで編集グリッドの PPQN を変えても、
保存・再読込・書出しを経て元の MIDI データを失わない。
[project 層の契約](tim-02-ppqn-smf-cross-golden.md)に加え、
app の公開 op からこの一連の操作を検証する。

## 受入条件

- Format 1 / division 480 を PPQN 960 のプロジェクトに読み込む。
  グリッド変更は musical clip の配置だけを再投影し、source の division、
  note ticks、SMF の tempo・CC64・track/event 順序、clip の再生範囲を保つ。
- Exact で表現できない配置は、revision・PPQN・clip・source を変えずに拒否する。
  Floor 指定で再試行した場合、丸めは project grid に限る。
- 保存・再読込後も、明示した Format 1 / division 480 の出力が変更前と一致する。
  現行の省略値は source provenance から選び、project PPQN には連動しない。
  同一 division の変換誤差はゼロで、再 import は元と同じデータを新しい source に格納する。

## 対象外

clip 配置は fixture の準備であり、公開 op を追加しない。
core/player の動作、Format 0 の横断検証、実 OS MIDI・GUI・Plugin ABI、
AudioLens 精度・3 OS CI・製品受入は本 slice の判定に含めない。
