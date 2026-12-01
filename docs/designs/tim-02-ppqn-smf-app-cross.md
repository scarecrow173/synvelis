---
id: "DESIGN-Tim02PpqnSmfAppCross02"
type: "design"
status: "draft"
title: "TIM-02 PPQN × SMF app cross-chain の検証境界"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  realizes:
    - "docs/specs/tim-02-ppqn-smf-app-cross.md"
---

# TIM-02 PPQN × SMF app cross-chain の検証境界

project 層は tick の再投影と SMF provenance を管理する。
app 層は公開 op の引数、session の mutation gate、bundle と SMF の I/O を扱う。
project 層 cross-golden が `ProjectOp` と `InMemoryStore` を直接使うのに対し、
本 fixture は `UiRuntime::dispatch_op` → `Service::call` → `AppService` →
`SynvelisApp` と実ファイルを通す。binding の UI 操作そのものは検証しない。

clip 配置だけは `AppService::app_mut()` から `AddTrack` / `AddLane` /
`AddClip` で準備する。製品 op が使うものと同じ live project を参照するが、
これらの準備操作を公開 op の成功件数には含めない。

入力 SMF は exporter で生成せず、3 track の固定 wire bytes とする。
期待する note tuple と clip tick は固定値で照合し、document 全体の比較で
同 tick の CC64 → NoteOn を含む順序を確認する。保存後に未保存の
PPQN 変更を挟むため、reload が no-op なら復元後の PPQN 照合が失敗する。

core/player は変更しない。これは headless app の例示テストであり、
実 MIDI Timestamp、GUI、Plugin ABI、3 OS CI や製品受入の証拠ではない。
