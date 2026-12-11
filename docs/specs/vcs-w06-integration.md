---
id: "SPEC-VCSW06Integration760"
type: "spec"
status: "active"
title: "VCS-W06 書き込み・マージ統合受入"
created: "2026-12-02"
updated: "2026-12-11"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/760"]
  related: ["docs/specs/vcs-w01-stage.md", "docs/specs/vcs-w02-commit.md", "docs/specs/vcs-w03-sync.md", "docs/specs/vcs-w04-merge.md", "docs/specs/vcs-w05-resolve.md", "docs/specs/render-checkpoint.md"]
---

# VCS-W06 書き込み・マージ統合受入

W06 は Stage、Commit、Sync、semantic merge、Controlled Apply の組み合わせを検証する。W01〜W05 の実装は変更しない。各操作の receipt と、Git の参照・オブジェクト・index、または Project の保存・再読込・Undo で確かめた結果を別々に記録する。W06 の Case ID と証拠は、VCS-06 の read-only/restore 受入とは独立させる。

## 故障時の不変条件

- 公開前に拒否またはキャンセルした処理は、既存の ref、index、作業ファイル、Project の状態を変えない。
- Push を公開したか確認できない場合は成功と報告しない。再照合は読み取りだけで行い、同じ ref 更新を繰り返さない。
- 中断後に確定できない状態は成功と報告しない。再起動後に継続できない場合は残留物・再試行結果を記録し、回復済みと判定しない。
- 欠落 asset、不明な plugin state、schema 不整合は競合として扱う。解決可能な部分だけを適用しない。
- RT の処理に Git、merge、永続化を移さない。診断や証拠には承認票、credential、hook の生出力を記録しない。
- OnCommit の後続 Render attach は Git commit を変更しない。Commit 非対応、Push 失敗、Render 失敗を区別する。

## 受入の範囲

OS-L1 は Windows、macOS、Linux の実行結果を別々に判定する。実 2Window と conflict UI は GUI-L2、実 HTTP/SSH・credential・ネットワーク障害は EXT-L3 として記録する。headless、ローカル通信、テスト用の組み合わせで得た結果は、未実施の製品経路や環境に転用しない。Case 一覧は [テスト仕様](../test-specs/vcs-w06-integration.md)、現行 Windows lane の統合実測は [final matrix 台帳](../../evidence/vcs-write/final-matrix/ledger.md) を参照する。旧 [W06 台帳](../../evidence/sv760/ledger.md) は初期 slice の記録であり、現行 verdict の根拠にしない。

かつて production seam が不足していた二 lane（production automatic `OnCommit`→Render attach、input boundary / `input_writer` oracle）は、#953 / #954 の実装（#958 / #963）で production 経路が成立し、2026-12-11 に final matrix で再実走した。当時の seam 不足の分析は [production seam 台帳](../../evidence/vcs-write/production-seams/ledger.md) に履歴として残る。render backend と manifest attach の実行経路、device-backed input feed は依然として未配線であり、それらを要求する lane は Pass にしない。
