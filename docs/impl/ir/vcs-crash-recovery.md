---
id: "IMPL-VCSCrashRecovery778"
type: "impl"
status: "active"
title: "FAULT-04 中断回復の実装記録"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/designs/vcs-crash-recovery.md"]
  related: ["docs/test-specs/vcs-crash-recovery.md"]
---

# FAULT-04 中断回復の実装記録

Commit の回復は `synvelis-library` の Git adapter に置いた。Git と共用する `index.lock` は引き続き維持し、Synvelis writer 間の所有権に限って OS の排他を加えた。Coordinator の承認範囲で、所有権競合を表す `CommitViolation::IndexLocked` を追加した。

Apply の照合は `synvelis-project` の merge resolve に置いた。通常の Apply と異なり、`Pending` を読み込んだ場合は terminal 記録だけを更新する。共通 journal の永続化形式と依存関係は変更していない。

W06 の既存 probe を回復が失敗すれば落ちる試験に変更した。Commit は実プロセスを強制終了する。Apply は journal 書込障害と bundle 再オープンによる再起動相当の試験であり、実プロセス kill は実施していない。結果と未実施の範囲は[台帳](../../../evidence/sv778/ledger.md)に記す。docs index は Coordinator が統合時に整備する。
