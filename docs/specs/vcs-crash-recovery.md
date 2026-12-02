---
id: "SPEC-VCSCrashRecovery778"
type: "spec"
status: "active"
title: "VCS Commit と Apply の中断回復"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/778"]
  related: ["docs/specs/vcs-w02-commit.md", "docs/specs/vcs-w05-resolve.md", "docs/specs/vcs-w06-integration.md"]
---

# VCS Commit と Apply の中断回復

[W06 の観測](../../evidence/sv760/ledger.md)では、公開前に終了した Commit が index をロックしたまま残り、Apply は再オープン後に `Pending` を確定できなかった。回復できる証拠が残っている場合は、次の操作でこれらを確定する。

- **04-A:** 次の Commit は、終了した Synvelis の所有物と確認できた残留物だけを回収する。生存中の writer と所有者不明の `index.lock` は変更せず、`IndexLocked` を返す。同じ意図を再試行しても Commit を二重に公開しない。
- **04-B:** `Pending` があれば、新しい Apply を実行せず Live と固定入力を照合する。適用済みと確認できれば元の適用結果を返し、未適用と確認できれば `Failed` に確定する。どちらも revision、Undo、Saved HEAD、Git を変更しない。証明できない場合は適用せず停止する。

Stage、Sync、semantic merge の計画生成、読み取り専用 VCS の契約は変更しない。電源断、実リモート・ネットワーク障害からの復旧、回復 UI は対象外。判定条件は[設計](../designs/vcs-crash-recovery.md)、独立した観測方法は[テスト仕様](../test-specs/vcs-crash-recovery.md)を参照する。
