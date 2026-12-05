# sv28 ruviform pin 437aaa8a short-path mirror evidence

- 記録日: 2026-12-06
- 原因: Dispatch worktree `G:/orca/workspaces/synvelis/sv28-pin-437aaa8a` で `mise run verify-full` を実行すると、最初の `cargo fmt --all -- --check` が Windows 長パス制限により `ファイル名または拡張子が長すぎます。 (os error 206)` で起動できなかった。raw log: `sv28-ruviform-pin-437aaa8a-verify-full-orca-path-os-error-206.txt`。
- 分類: product Fail ではなく InfrastructureFailure。canonical lane 03 の dispatch path 実行は NotRun/InfrastructureFailure。検証は事前承認済みの短パス mirror 手順で実施する。
- mirror path: `G:/sv28v437`（検証専用。実装・commit・push・docs/evidence 生成には使わない）

## identity 照合

mirror 作成時の実測:

| 項目 | Dispatch worktree | mirror `G:/sv28v437` |
| --- | --- | --- |
| HEAD | `76656f134f83e358da5c645fb9c4bac856392c62` | `76656f134f83e358da5c645fb9c4bac856392c62` |
| `git hash-object Cargo.lock` | `ae6585a3350d71195717c0ceb30460128bde551d` | `ae6585a3350d71195717c0ceb30460128bde551d` |
| `git diff --binary HEAD` hash | `5a69b69b1553bf3f22dabb83120221b0a471fb0e` | `5a69b69b1553bf3f22dabb83120221b0a471fb0e` |
| tracked status | `M Cargo.lock` のみ（untracked evidence を除く） | `M Cargo.lock` のみ |

mirror には Dispatch worktree と同じ HEAD を checkout し、`git diff --binary HEAD -- Cargo.lock` を `git apply` して tracked diff を再現した。patch hash は `5a69b69b1553bf3f22dabb83120221b0a471fb0e`。mirror lane の結果は、実行 path と本 identity 照合を明記した場合だけ canonical evidence として使う。

mirror には独自変更を加えない。検証完了後、独自変更がないことを確認して `git worktree remove --force` で除去する。最終除去結果は validation summary に追記する。

## final integrated HEAD での再照合

canonical lane の最終実行前に Synvelis `origin/main` が `6dd97f39bf36e8229d048383cd259389568aa763` へ進んだため、Dispatch worktree と mirror をともに fast-forward した。`76656f13..6dd97f39` は TIM-04 save-path wiring / docs index / evidence で、Cargo.lock diff 0 だった。fast-forward 後の実測は `sv28-ruviform-pin-437aaa8a-integration-raw.txt` に記録し、両 tree で HEAD `6dd97f39bf36e8229d048383cd259389568aa763`、Cargo.lock hash `ae6585a3350d71195717c0ceb30460128bde551d`、Cargo.lock diff hash `5a69b69b1553bf3f22dabb83120221b0a471fb0e` が一致した。final `verify-full` はこの同一性を確認した mirror `G:/sv28v437` で実行する。

final `verify-full` は mirror で exit 0 だった。mirror には複製した `Cargo.lock` diff 以外の独自変更がないことを確認し、検証完了後に `git worktree remove --force G:/sv28v437` で除去した。除去記録は `sv28-ruviform-pin-437aaa8a-integration-raw.txt` に追記した。
