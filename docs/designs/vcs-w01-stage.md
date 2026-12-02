---
id: "DESIGN-VCSW01StageContract755"
type: "design"
status: "draft"
title: "VCS-W01 Stage — 観測と適用の境界"
created: "2026-12-01"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/755"]
  implements: ["docs/specs/vcs-w01-stage.md"]
  related: ["docs/impl/ir/vcs-w01-stage.md"]
---

# VCS-W01 Stage — 観測と適用の境界

## 型の責務

Project の write module が intent と receipt を定義し、Git adapter が既存の `GitVcsProvider` に実装する。`ProjectScope` / `ProjectRelativePath` は既存コンストラクターで再検査し、write 対象ではドライブ・代替ストリーム構文に使われる `:` も拒否する。`StagePathRole` は保存プロジェクト文書と関連 asset を区別するための暫定分類である。Library の `AssetKind` はファイル、リンクなど観測対象の種類を表し、stage の用途を表さないため採用しない。

`IndexGeneration` は観測範囲の比較トークンであり、tree OID や Project の content digest ではない。HEAD OID の長さはリポジトリの object format に従う。`ProjectRevision` の比較と承認チケットの検査は I/O なしで行う。承認の取得、workspace への provider binding、呼び出し中の Project revision の直列化は呼び出し元の責務とする。Git adapter は Project の状態を取得する port を持たない。

## Plan の観測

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

## Apply の事前検査

Apply は Plan receipt を受け取らない。intent と provider の結合を検査し、Git index と worktree を直接観測する。従来の Plan は未追跡・削除を候補としないため、Apply が扱う入力の一部は Plan の `Candidate` にならない。

| 入力・状態 | Apply の判定 |
| --- | --- |
| 追跡済み通常ファイルの変更・削除、未追跡かつ非 ignored の通常ファイル | 明示選択されたパスだけを準備 |
| 変更なし、選択済み通常ファイル | `Skipped` |
| ignored の未追跡パス、追跡も存在もしないパス、scope 外 | `Ignored` / `MissingInput` / `OutOfScope` |
| 既に staged、選択外の dirty、unmerged | 全体を拒否。サブモジュール内部の dirty は走査せず、gitlink の OID 変更は検査する |
| symlink/reparse point、Windows 予約名、`.git`、ディレクトリ、gitlink、入れ子の Git worktree | 適用しない。破損や競合と区別してパス別に記録 |
| LFS 属性・pointer、外部 content filter | `Unsupported`。既知 filter の実行設定を無効化し、選択対象の filter 属性そのものも拒否 |
| index が読み取り専用、lock を作れない、他プロセスが lock を所有 | `PermissionDenied` / `Failed` / `ExternalChange` |
| HEAD 未解決、split index、skip-worktree / assume-unchanged、不完全な観測 | `Unsupported` |

## Index トランザクション

最初の観測で実 index の全バイトを取得する。共有する `index.lock` を排他的に作り、全バイトが一致した場合だけ同じ Git 管理ディレクトリ内の private index にコピーする。Git はプロセスを直接起動し、固定引数と literal path を使う。`git update-index` は選択パスごとに private index にだけ実行し、credential helper、prompt、editor、lazy fetch、fsmonitor、hooks、optional lock を無効にする。固定引数の `--add` と `--remove` は引数で指定した一つのファイルにだけ適用される。Git 自身の組み込み文字コード・改行変換は残す。

置換前に新旧の全 index listing を比較し、選択外の内容・モードが一致することを確認する。HEAD、scoped generation、実 index 全バイト、status、選択パスの安全性・内容ハッシュを再照合し、追加・更新された blob が再計算した Git OID と一致することも確認する。変更がなければ実 index は書かない。変更がある場合は `index.lock` に書き、同期して閉じた後、実 index に rename する。通常の Git writer は同じ lock に従う。Git の stat/cache 拡張の保存や、独自 writer、HEAD、worktree、Git 設定をまとめてロックすることは保証しない。観測後の競合や敵対的なファイルシステム差し替えを隔離する sandbox ではない。

## 診断と復旧

一部のパスだけを準備できた場合は `PartiallyStaged`、全部失敗または公開処理が失敗した場合は `Failed` を返す。どちらも公開前なら private index を破棄する。`git update-index` が非ゼロ終了または signal で終了した場合は、分類前に HEAD、scoped generation、生 index、status、選択ファイルの内容ハッシュを再観測する。外部変更を確認できれば `ExternalChange` とし、確認できない失敗だけを backend の失敗とする。これは fail-closed を弱めず、外部変更を backend 故障として誤分類しないための再分類である。実 index が元のバイト列のままなら `Restored`、自分が作ったファイルの後始末ができなければ `Required` と安全な理由を返す。第三者が書いた index を復元操作で上書きしない。失敗パスは `Failed`、公開しなかった準備済みパスは `Skipped` と記録する。object store に書いた未到達 blob は削除しない。

Receipt の公開契約には生の stderr を載せない。開発/debug build では、失敗した Git コマンドについて `STAGE_GIT_FAILURE` の JSON 行を stderr へ出し、boundary、コマンド種別、exit code/signal、パスを伏字にした stderr を残す。credential helper は無効のままとし、release build では出力しない。

取消は read、準備、公開の各境界で確認する。rename 後に取消結果へ変換せず、その時点で確定した世代を返す。Receipt は元の選択位置だけを出し、生の stderr は返さない。成功結果は同一 provider の最新一件を保持し、同一 intent と HEAD・公開 index の一致を確認した場合だけ再送する。`ApplyJournal` は ProjectController 向けのため再利用しない。この履歴は provider 終了で失われ、永続 ACK gap やクラッシュ後の lock 回収を保証しない。
