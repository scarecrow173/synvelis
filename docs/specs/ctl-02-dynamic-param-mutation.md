---
id: "SPEC-ctl02-dynamic-param-mutation"
type: "spec"
status: "proposed"
title: "CTL-02 接続後のプラグインパラメータ変更"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
    - "docs/specs/ctl-02-param-snapshot-consumer.md"
---

# CTL-02 接続後のプラグインパラメータ変更

グラフに接続したプラグインがパラメータを削除・再追加しても、旧 Stable Parameter の書き込みが別のパラメータやインスタンスに届かないことを検証する。このスライスは Issue `#122` の headless consumer 部分に限る。

## 契約

- 同じ接続に対する非 RT の状態復元は、処理を停止・非アクティブ化してから実施する。変更通知による無効化は列挙より先に consumer に反映し、列挙が失敗しても旧 token を利用できない。
- 削除済み ID は `ParamRemoved`、再追加後の旧 token は `CapabilityGenerationMismatch`、未列挙 ID は `UnknownParam` として区別する。既存 binding を同名や raw ID 一致だけで復活させない。現在の世代で検証された別 target の token は配信できる。
- PCM は操作対象と別インスタンスの信号を分けて観測し、拒否された値がどちらにも反映されないことを確認する。

## 受入の範囲

VST3 の標準的な動的パラメータ追加・削除は `Unsupported`。検証するのは fixture-private fault injection に対する拒否である。CLAP のローカル結果も upstream capability を `Verified` に変更しない。GUI/Automation/Save/Undo、Channel mismatch 承認、Realtime/Offline parity、2Window、AudioLens、output Reported、PC-C6/SF-06、RT direct proof、3OS と merge 後の統合 CI は別の受入ゲートとする。
