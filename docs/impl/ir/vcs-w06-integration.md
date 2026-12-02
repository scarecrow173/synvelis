---
id: "IMPL-VCSW06Integration760"
type: "impl"
status: "active"
title: "VCS-W06 書き込み・マージ統合検証の実装記録"
created: "2026-12-02"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  implements: ["docs/designs/vcs-w06-integration.md"]
  related: ["docs/test-specs/vcs-w06-integration.md"]
---

# VCS-W06 書き込み・マージ統合検証の実装記録

`synvelis-library` は製品 write port を実 Git とローカル bare remote で検証する。`synvelis-project` は Controlled Apply の journal 境界と、危険な入力を部分適用しないことを検証する。`synvelis-workspace` は実 Git の分岐からの適用と二つの headless view、RT ingress の補助試験、既存 RCP とのテスト用組み合わせを検証する。

既存の `mise run test <package>` で全 W06 テストを実行できるため、専用タスクと Workflow は追加しない。W01〜W05 と RCP の製品コード、read-only の証拠は変更しない。

## 実装範囲外の観測

Commit を pre-commit 中に強制終了した場合、W02 の ref 公開は起きないが `index.lock` と scratch ディレクトリが残る。新しい provider での再試行も失敗する。Controlled Apply は terminal journal 発行に失敗した後、履歴を失った writer を開き直しても二重適用しないが、結果を確定できない。どちらも自動回復の Pass にはならない。

実行条件と観測値は [W06 台帳](../../../evidence/sv760/ledger.md) を参照する。docs index は統合時に Coordinator が整備する。
