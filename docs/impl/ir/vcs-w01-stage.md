---
id: "IMPL-VCSW01StageContract755"
type: "impl"
status: "completed"
title: "VCS-W01 Stage Plan / Apply 実装記録"
created: "2026-12-01"
updated: "2026-12-02"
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
