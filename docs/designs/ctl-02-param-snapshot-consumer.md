---
id: "DESIGN-5uRP8chPbGa4mDf3exVXzB"
type: "design"
status: "draft"
title: "CTL-02 host snapshot と stamped install の接続"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  realizes:
    - "docs/specs/ctl-02-param-snapshot-consumer.md"
---

# CTL-02 host snapshot と stamped install の接続

`RoutingEngine` が公開済み世代の接続から control を取り出すとき、その接続の `PluginHandle` に対する照会口も渡す。`GetParameterSnapshot` は registry の読み取りで、plugin の列挙 hook を呼ばない。照会口を保持するのは non-RT control surface だけである。`ReenumerateParameters` は処理を静止させた呼び出し元が明示的に実行する。tick、render、event apply からは走査しない。

`ParamDispatch` は host status と観測済み lineage を `ParamTargetTable` に同期する。初回 bind で host の `CapabilityGeneration` に紐づいた `ParamWriteToken` を得る。これは `BindingGeneration`（target の結び直し）、graph generation（公開グラフ）、project port fingerprint（従来の `PluginParameterBinding.capability_generation`）とは独立している。旧 token を refresh で現在の epoch に更新しない。

ParameterValue を含む snapshot-backed plan は token とともに検証して install する。MIDI 更新や transport metadata 再構築で保持したイベントにも元の token を使う。純粋な MIDI plan と snapshot 口を持たない legacy host は従来経路を使う。照会に失敗した snapshot-backed 接続は静的カタログにフォールバックしない。

世代が変わったときは既知の旧 stamp を RT 側でも無効化する。bridge の RT 検査は stamp と整数の照合だけであり、snapshot の所有や走査は non-RT に残す。
