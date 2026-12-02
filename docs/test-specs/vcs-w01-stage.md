---
id: "TSPEC-VCSW01StageContract755"
type: "test-spec"
status: "draft"
title: "VCS-W01 Stage — Plan / Apply Git fixture 検証"
created: "2026-12-01"
updated: "2026-12-02"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/755"]
  verifies: ["docs/specs/vcs-w01-stage.md"]
---

# VCS-W01 Stage — Plan / Apply Git fixture 検証

## Rules

`synvelis-project` の契約テストは Git を使わず、承認、選択、revision、世代トークン、HEAD の形式、パス検証と Debug の伏字を確認する。`synvelis-library` の Plan と Apply は同じ fixture helper で独立した一時 Git repository を作る。`git` がなければ成功扱いにしない。

## Examples

Plan の接尾辞は `VCSW-STAGE-PLAN-` を前置する。[Plan 証拠台帳](../../evidence/sv755/vcs-w01-stage-plan.md) に残る `APPLY-UNSUPPORTED` は stub 時点の過去の結果であり、現在の Plan fixture はその呼び出しを行わない。

| 接尾辞 | 期待結果 |
| --- | --- |
| `TRACKED` / `REPLAY` | 追跡済み変更は `Planned` / `Candidate`。再計画で receipt が一致 |
| `UNAPPROVED` / `CANCEL` | 空の承認を拒否。取消は初回観測より前の境界で記録 |
| `MISSING-UNTRACKED-REDACTION` | 欠落と untracked を区別して拒否し、変更なしは `Skipped`。合成チケット・パスは receipt に出さない |
| `CONFLICT` / `GITLINK` | 競合を拒否し、index の gitlink は未対応とする |
| `DIRTY` / `STALE-INDEX` / `STALE-HEAD` | 選択外変更、古い index または HEAD を拒否 |
| `UNRESOLVED-HEAD` | 未解決 HEAD を確定済みの unborn と扱わない |

Apply の実行結果は [Apply 証拠台帳](../../evidence/sv755/vcs-w01-stage-apply.md) に記録する。

| Case | 成功と判定する観測 | Windows headless |
| --- | --- | --- |
| `VCSW-STAGE-01` | 選択した通常ファイルの更新・削除・非 ignored の追加を実 index に公開する。`[` を含む名前（Unix は `*` と `?` も含む）は literal とする。HEAD、選択外の index entry、worktree bytes は不変 | Pass。Unix 固有の文字は NotRun |
| `VCSW-STAGE-02` | 組み込み文字コード変換の失敗が `PartiallyStaged` / `Restored` になる。失敗パスは `Failed`、準備済みパスは `Skipped` で、実 index はバイト単位で不変 | Pass |
| `VCSW-STAGE-03` | 未承認、不一致 revision、traversal、範囲外、ignored、欠落、LFS、gitlink、unmerged と読み取り専用 index を拒否する。Unix では symlink も確認し、合成チケット・パス・credential は診断に出さない | Pass。symlink/reparse point の実 OS 検証は NotRun |
| `VCSW-STAGE-04` | 外部 writer の lock、範囲外に staged 済みの入力、準備中に原子置換で変化した worktree、準備用 Git コマンド失敗と同時の外部変更、同じ scoped generation の外部 index 書き込みを検出する。外部 index・lock を上書きしない | Pass |
| `VCSW-STAGE-05` | lock 取得後に取消。観測した境界を記録し、実 index・HEAD・status が不変で private index・自分の lock を残さない | Pass |
| `VCSW-STAGE-06` | 成功の応答を失った intent を同じ provider へ再送すると、作業中の新しい内容を stage せず元の receipt を返す。provider 再作成後は stale intent を拒否する | Pass |

## Guarantees

Git fixture は `git rev-parse`、index 世代、`git ls-files --stage`、`git status --porcelain`、生 index と必要な worktree bytes を独立の oracle とする。fixture setup の stage や commit は比較区間の外で行い、並行 case だけ明示的な外部変更を区間内に入れる。準備中の編集は private index 出現を同期点とし、準備時間を保持する sparse ファイルと原子置換を使う。truncate 中の非原子的なバイト列を Git へ読ませることは oracle にしない。拒否の Pass は拒否が正しいことを示し、stage 成功を示さない。

## Non-goals

再起動・電源断後の復旧、全 OS の ACL・reparse point・LFS・ignore matrix、remote credential、GUI、3 OS の最終受入はこの fixture の保証に含めない。
