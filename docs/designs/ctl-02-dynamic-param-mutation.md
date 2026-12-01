---
id: "DESIGN-ctl02-dynamic-param-mutation"
type: "design"
status: "draft"
title: "CTL-02 停止中の状態復元と token 無効化"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  realizes:
    - "docs/specs/ctl-02-dynamic-param-mutation.md"
---

# CTL-02 停止中の状態復元と token 無効化

`StatefulRoutingComposition` はアクティブなグラフ世代と接続済み endpoint を確認する。呼び出し元が audio driver を停止した状態で、元のインスタンスに `StopProcessing` → `Deactivate` → `RestoreState` → 通知 drain を実行する。復元データは opaque bytes とし、RFDP 形式の知識は実 ABI テストに限定する。

`RoutingControlDispatch` は再列挙前に host publication を取得する。`Invalidated` を `ParamTargetTable` に同期し、該当 processor の待機中の書き込みを破棄してから `ReenumerateParameters` を要求する。後段の scan が失敗しても、その時点で旧 token は無効である。成功時は新しい publication の binding を検証してから、元の音声処理ジオメトリで `Activate` → `StartProcessing` を実行する。

plugin capability 世代は graph 世代や project port fingerprint と別である。`ParamDispatch` は無効化時に旧世代の raw ID 所有権を解放するが、旧 token は拒否理由を決める履歴として残す。古い target は、別の target が同じ raw ID の現行 token を取得しても、古い世代として拒否される。

Ruviform は lifecycle hook、通知、snapshot、bridge token の契約を所有する。Synvelis は同じ実インスタンスへの接続、順序、consumer token と PCM の検証を所有する。Ruviform の採用は単一 Git source の lockfile 更新と vendor 同期だけであり、manifest に `rev` を固定しない。
