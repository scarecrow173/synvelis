---
id: "TSPEC-sv274-native-luau-analyzer"
type: "test-spec"
status: "approved"
title: "SV274: native Luau analyzer の OS-L1 検証"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/274"
  verifies:
    - "docs/specs/sv274-native-luau-analyzer.md"
---

# Native Luau analyzer の OS-L1 検証

| Case | 対象 | 合格条件 |
| --- | --- | --- |
| N-T01 | 実 CLI・live registry | clean、構文、未知名、誤引数、補完、revision、native provenance を実バイナリの envelope で確認する。 |
| N-T02 | 実 native adapter | Property/Binding/Keyword、UTF-8・CRLF の範囲、欠落 cursor、未広告の補完、言語不一致を確認する。 |
| N-T03 | 型定義の生成と寿命 | 既存の snapshot fixture から生成し、非公開・未対応の項目を補完しないこと、同一インスタンスへの定義変更・削除を拒否すること、再接続で新しい定義を使うことを確認する。Project 用 alias は一度だけ出力する。 |
| N-T04 | エラー変換と CLI 分離 | 欠落メタデータ、契約版の不一致、native 初期化失敗、拡張子・非 UTF-8・無効カーソル、`script run` 拒否を確認する。 |

N-T01 と N-T04 の CLI ケースは `mise run test-cli` に含める。
adapter と生成器はそれぞれの package を検証し、headless 依存検査で
GUI フレームワークが入っていないことを確認する。結果と未実施の gate は
[証跡台帳](../../evidence/sv274/issue-274-native-luau-analyzer-ledger.md) に分けて記録する。
