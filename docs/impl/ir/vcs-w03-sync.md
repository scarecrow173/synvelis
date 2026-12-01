---
id: "IMPL-VCSW03RemoteSync757"
type: "impl"
status: "active"
title: "VCS-W03 Remote Sync 実装記録"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/designs/vcs-w03-sync.md"]
  related: ["docs/test-specs/vcs-w03-sync.md"]
---

# VCS-W03 Remote Sync 実装記録

`synvelis-project/src/vcs/sync.rs` に read・approval・push・reconciliation の型を定義し、`VcsWriteProvider` に公開した。既存 provider 用の既定実装は `Unsupported` を返し、read port は変更しない。

`synvelis-library/src/git/sync.rs` ではローカル bare remote の ref と source の commit を比較し、承認後に Git receiver の ref transaction で期待 OID を検証する。`GitRunner` に入力と出力を制限したローカル実行経路を追加した。tracking ref の観測を送信成功の判定に流用せず、確定応答を失った場合は別の read 操作で照合する。

検証対象と結果は [実行証拠](../../../evidence/sv757/vcs-w03-sync.md) を参照。対象 SHA の OS-L1 最終受入と HTTP/SSH の実 credential E2E は W06/REAL lane を含む後続検証に残す。
