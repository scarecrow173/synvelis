---
id: "DISC-ctl02-dynamic-param-mutation"
type: "discovery"
status: "resolved"
title: "CTL-02 接続を維持したパラメータ変更の調査"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/ruviform/pull/1117"
    - "docs/discovery/ctl-02-param-snapshot-consumer.md"
  motivates:
    - "docs/specs/ctl-02-dynamic-param-mutation.md"
  informs:
    - "docs/designs/ctl-02-dynamic-param-mutation.md"
---

# CTL-02 接続を維持したパラメータ変更の調査

既存 surface は成功した scan の戻り値を同期するが、通知 drain 後に scan が失敗すると旧 publication を保持する。Ruviform PR `1117` の deactivate hook により、ホストやグラフを作り直さずに、この順序を独立に検証できる。

同じ raw ID を持つ新インスタンスを作る試験は graph/instance pin の回帰にはなるが、同一インスタンス上の旧 plugin capability の失効を確認できない。production composition の同じ接続で状態を復元し、既存の control surface を使う方法なら、失効の前後で同じ接続を観測できる。

## Evidence

- Ruviform `main` の先端と PR `1117` の merge commit は `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` で一致した。
- `sync-ui-deps` は lockfile を更新しない。Coordinator が `Cargo.lock` の scoped 更新を明示承認し、その後に vendor を同期した。
- upstream の N1–N5 は Windows x64 のローカル証跡。merge 後の統合 CI は `NotRun` として区別する。
