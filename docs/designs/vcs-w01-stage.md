---
id: "DESIGN-VCSW01StageContract755"
type: "design"
status: "draft"
title: "VCS-W01 Stage Plan — 観測と適用の境界"
created: "2026-12-01"
updated: "2026-12-01"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/755"]
  implements: ["docs/specs/vcs-w01-stage.md"]
  related: ["docs/impl/ir/vcs-w01-stage.md"]
---

# VCS-W01 Stage Plan — 観測と適用の境界

## 型の責務

Project の write module が intent と receipt を定義し、Git adapter が既存の `GitVcsProvider` に実装する。`ProjectScope` / `ProjectRelativePath` は既存コンストラクターで再検査し、write 対象ではドライブ・代替ストリーム構文に使われる `:` も拒否する。`StagePathRole` は保存プロジェクト文書と関連 asset を区別するための暫定分類である。Library の `AssetKind` はファイル、リンクなど観測対象の種類を表し、stage の用途を表さないため採用しない。

`IndexGeneration` は観測範囲の比較トークンであり、tree OID や Project の content digest ではない。HEAD OID の長さはリポジトリの object format に従う。`ProjectRevision` 比較と承認チケットの検査は I/O なしで行う。利用者の承認取得と、承認対象の workspace への provider binding は呼び出し元の責務とする。

## 事前検査

Repository root の `working_status`、設定済み project/blob scope の `resolve_staged_snapshot`、パス分類、再度の `working_status` の順に処理する。観測間の HEAD・index 世代・status の差を検出したら結果を拒否する。status 行の一致はファイル内容の一致を保証しない。index 世代は既存 read API の範囲に従い、status の未収録行、観測間に元へ戻る変更、観測直後の変更は保証外とする。

| 条件 | 判定 |
| --- | --- |
| 承認・パス・期待値・Project revision の形式/整合性違反、provider scope 不一致 | Git 読み取り前に `Rejected` |
| 期待と観測の HEAD / index 不一致、観測間の差 | `ExternalChange` |
| 追跡済みの変更、通常ファイル、観測済み blocker なし | `Candidate`。未確認の検査を残す |
| 変更なし、通常ファイル | `Skipped` |
| ステージ済みの変更、選択外の変更、競合 | `Rejected` |
| untracked、必要な index entry または worktree ファイルがない | `Rejected`。index entry がない理由を ignored と断定しない |
| index 上の symlink / gitlink、worktree 上の symlink / reparse point | `Unsupported`。worktree は Git が区別しない型変更を各成分の metadata で確認する |
| 観測時に権限拒否を受けた | `PermissionDenied`。index 更新権限は未確認 |
| 欠損した HEAD と unborn HEAD を区別できない、不完全な staged snapshot | blocker が確定しなければ `Unsupported` |
| LFS の属性・フィルター・object、実効 ignore 規則、書き込み権限、適用直前の再検査 | 保留。`Planned` だけでは適用を許可しない |

パスの metadata 観測はロックや原子的なパス解決を提供しない。Git の status は既存 read provider を通り、任意の外部 filter を含む信頼できない Git 設定の隔離までは行わない。apply の実装では観測をそのまま書き込み許可に使わず、設定とパスの安全性も適用境界で再検査する。

## 診断と復旧

Receipt はパス文字列ではなく選択位置を使う。既存 `VcsError` から種別だけを取り出し、詳細を再出力しない。取消は read の前後とパス処理の境界で確認する。既存 `ApplyJournal` は ProjectController の適用向けであり、Git index のクラッシュ復旧手段として再利用しない。
