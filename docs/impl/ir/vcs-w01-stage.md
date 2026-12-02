---
id: "IMPL-VCSW01StageContract755"
type: "impl"
status: "completed"
title: "VCS-W01 Stage Plan / Apply 実装記録"
created: "2026-12-01"
updated: "2026-12-03"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/755"]
  implements: ["docs/designs/vcs-w01-stage.md"]
  related: ["docs/test-specs/vcs-w01-stage.md"]
---

# VCS-W01 Stage Plan / Apply 実装記録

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

## Apply continuation

開始 base `472bae9db2ba671966b16746a6c1da3a546c7035` の write 実装では Plan が read port で status と staged snapshot を分類し、Apply は `Unsupported` 固定だった。`git/commit.rs` は private index と `index.lock` で W02 の入力を固定するが、公開対象は ref なので Stage の実 index 置換には流用しない。`git/objects.rs` のローカル子プロセス捕捉は固定引数・出力量・取消処理を再利用できる。

`git/stage.rs` が事前検査、private index、実 index との全バイト比較、atomic rename を担当する。`git/write.rs` は新しい adapter を呼び出し、既存の Plan 分類を保持する。`vcs.rs` には provider 内の最新成功 receipt の保管だけを追加し、read trait、read semantics、read-only oracle、W02/W03 の振る舞いを変更しない。`vcs/write.rs` に理由・公開境界・全体失敗の語彙を追加し、intent の Debug は選択件数だけを出す。

実 index に適用してから復元する方式は採用しない。他の Git writer の成果を巻き戻すおそれがあるためである。scoped `IndexGeneration` 単独の CAS も採用しない。通常の Git writer とは index lock で排他し、公開直前に生 index を再照合する。成功の再送キャッシュは W02 と同様に provider ローカルとし、Project の `ApplyJournal` を複製しない。再起動と複数成功をまたぐ永続的な再送、全パス解決の OS sandbox、電源断の耐久性は別途設計が必要である。

Ruviform 還元候補は、Git の排他 index lock・private index・原子的置換・取消の組である。Project scope や DAW の asset/role を必要とせず、別のローカル Git consumer にも適用できる。一方、二番目の consumer と OS 横断の要件は本 slice で検証しないため、共通化の実装は行わない。

Apply の実行結果は [Apply 実行証拠](../../../evidence/sv755/vcs-w01-stage-apply.md) を参照。docs index は Coordinator が統合時に整備する。


## SV790 race/timing continuation

開始 base は `74a835823db8f8eb88d69252609124474dd0b5f6`。Ubuntu CI run 46933388539 では `vcsw_stage_04_detects_worktree_edit_during_preparation` が `[BackendFailure]` を返し、同 run の Windows/macOS と次の main run は成功した。`86095c6a..4b041443` は TIM-02 だけの差分で、VCS-W01 のコード差はない。

`BackendFailure` に到達する経路は次の通り。replay cache の mutex poison、実 index/scratch index の読み取り・書き込みエラー、`index.lock` / scratch / private index の作成エラー、private index への `git update-index` の非ゼロ終了または signal、`index.lock` への書き込み・sync・rename エラー、cleanup/release エラーである。権限エラーだけは `PermissionDenied` に分類する。`git` 子プロセスの spawn/capture 失敗と、`ls-files`・`status`・`check-attr`・`hash-object` などの非ゼロ終了は `IncompleteObservation` へ潰れ、boundary と stderr が失われていた。`update-index` も exit status と stderr を receipt または test outputへ残さなかったため、CI の一度きりの失敗では prepare/publish/lock/cleanup のどこで何が起きたか判別できなかった。

WSL Ubuntu（git 2.43.0）の補助再現では、large file を truncate しながら private index の `git update-index` と競合させると、stderr を出さない exit 135（SIGBUS）が 40 回中 35 回観測された。これは fixture が使っていた非原子的な truncate/write が Linux 上で Git の worktree 読み取りと重なった場合に、子プロセスが内容を返す前に落ちることを示す。Windows では同じ test がローカルで再現せず、CI の単発失敗はインフラ flake ではなく、外部編集 race と fixture の注入位置に依存する Linux で顕在化しやすい事象と分類した。同時に、prepare 失敗後に外部変更を再観測しない実装は、原因として外部変更が見える場合でも `BackendFailure` に倒れる分類上の欠陥だった。

修正は二つの境界に分けた。製品コードは `update-index` 失敗後に HEAD、scoped generation、生 index、status、選択ファイルの内容ハッシュを再観測し、差異を確認できた場合だけ `ExternalChange`、確認できない場合は従来どおり `BackendFailure` とする。公開契約は変えない。debug build では `STAGE_GIT_FAILURE` JSON に boundary、コマンド種別、exit code/signal、パス伏字済み stderr を出す。fixture は `VcsGitFixture::write_atomic` で編集を原子置換にし、private index の出現を同期点、sparse file を準備時間の保持に使う。`vcsw_stage_04_classifies_interrupted_backend_as_external_change` は encoding error による backend 失敗と外部編集が共存したときの分類を直接検証し、`vcsw_stage_02` は外部変更がない失敗が `BackendFailure` のままであることを確認する。

残存する不確実性は、最終照合後から rename までの worktree 変更を Git の仕組みだけでは排除できない既存の設計限界である。ローカルの反復 Pass は Ubuntu CI の非再発を証明しない。再発時は `STAGE_GIT_FAILURE` の boundary/exit/signal/stderr で prepare の Git 子プロセス失敗と lock/cleanup 系を切り分ける。
