---
id: "DISC-145sfnZ4eQxsmrL92cTJvP"
type: "discovery"
status: "resolved"
title: "CTL-02 インスタンス別パラメータ列挙の移行調査"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/122"
    - "https://github.com/scarecrow173/ruviform/issues/1090"
  motivates:
    - "docs/specs/ctl-02-param-snapshot-consumer.md"
  informs:
    - "docs/designs/ctl-02-param-snapshot-consumer.md"
---

# CTL-02 インスタンス別パラメータ列挙の移行調査

## Summary

従来の production composition は descriptor ごとの静的な `ParamInfo` を processor ID で公開した。公開済みグラフの個々のインスタンスが認識する列挙と、別世代の列挙を区別できなかった。固定済みの Ruviform `4ad7e1e1` は host registry、capability generation、stamped install を提供する。

## 比較

静的カタログを維持すれば既存呼び出しを変えずに済むが、同じ ID の再登場や readonly の変化を認識できない。公開済み接続の handle から snapshot を取得すれば、検証対象と配信先を同じインスタンスに限定できる。`ParamInfoOwned` を静的 `ParamInfo` に変換する必要もない。

## 残る問い

CLAP の active 中の構造変更、VST3 の動的追加・削除、変更後の PCM 隔離は上流の lifecycle/negative matrix が揃うまで未受入とする。

## Evidence

- [Host/wire 実装記録](https://github.com/scarecrow173/ruviform/blob/4ad7e1e1bbadbac4c018fdd01689bf765eb5b491/docs/impl/ir/rf1090-host-wire-snapshot.md)
- [Bridge の世代検証](https://github.com/scarecrow173/ruviform/blob/4ad7e1e1bbadbac4c018fdd01689bf765eb5b491/docs/impl/ir/rf1090-bridge-generation-validation.md)
