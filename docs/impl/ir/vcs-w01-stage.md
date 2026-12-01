---
id: "IMPL-VCSW01StageContract755"
type: "impl"
status: "completed"
title: "VCS-W01 Stage Plan 実装記録"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/755"]
  implements: ["docs/designs/vcs-w01-stage.md"]
  related: ["docs/test-specs/vcs-w01-stage.md"]
---

# VCS-W01 Stage Plan 実装記録

## 変更前の診断

- `vcs/mod.rs` の `VcsReadProvider` は閲覧専用。`git/vcs.rs` の `working_status` は変更行、HEAD、観測時の index 世代を返し、`resolve_staged_snapshot` は設定済み project/blob scope の index mode と競合を返す。前者は ignored を列挙せず、後者の世代はリポジトリ全体の CAS ではない。
- `vcs/types.rs` の `ProjectRelativePath` / `ProjectScope`、`VcsObjectFormat`、`snapshot/types.rs` の `IndexGeneration` を再利用する。`vcs/types.rs` の serde 経路はパスのコンストラクターを通らないため、write intent の入口で同じ検証を実行する。
- `apply/mod.rs` は明示承認と `ProjectRevision` を使うが、対象は ProjectController の変更であり index ではない。`ApplyJournal` は複製せず、Git の永続化は後続に残す。
- `vcs03_git_provider.rs` の read-only oracle は変更しない。`vcs-integration.md` の「閲覧は常に read-only、暗黙の Git 書き換えは禁止」を保持する。新規 fixture は plan の独立した検証に限る。

## 実装境界

Project の `vcs/{mod,write}.rs` に write port と pure validation、Library の `git/{mod,write}.rs` に `GitVcsProvider` 用の adapter を追加した。Library の export は既存のものを使う。各 crate の `vcs_w01_stage_*` integration test で public API を検証する。依存追加、read trait や read backend の編集はない。

`StagePathRole` は stage 対象の用途に絞った。Git の object mode や Library の `AssetKind` と分離し、Project model に新しい恒久分類を追加しない。HEAD の不在は既存 status が broken HEAD と区別しないため `Unsupported` とした。`resolve_fixed_revision` も未解決を区別できず、ここで重ねて呼ぶ理由はない。

## 検証と引き継ぎ

対象 SHA、正規検証、実 Git の観測結果は [実行証拠](../../../evidence/sv755/vcs-w01-stage-plan.md) に記録する。観測前後の比較は実適用 CAS の証明ではない。形式証明・GUI・外部 gate は実行していない。

後続 slice では `git/write.rs` と write port の lease に加え、必要なら Git runner/config と index transaction、永続 journal の格納先、承認と Project revision を供給する controller 接続、実適用用 fixture の lease を確保する。その段階で shared 基盤への還元を判定する。docs index は Coordinator が統合時に整備する。
