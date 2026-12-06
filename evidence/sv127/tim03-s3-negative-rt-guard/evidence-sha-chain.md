# TIM-03 S3 evidence SHA chain

## commit 系列

| 役割 | SHA |
| --- | --- |
| base(= origin/main、S2 merge を含む) | `c251db23a2bc0ed109ff3c95530ca8a0e88c80b7` |
| docs commit(spec/design/test-spec) | `c8022d9b` |
| artifact generation HEAD = measurement HEAD(implementation commit) | `eb22b37ae46fbaf8727310a72a74e7b1b3575cd0` |
| evidence/docs commit(本ファイル群) | 本 commit 作成時に確定 |
| final head | push 時に確定 |

## measurement HEAD の選別根拠

全 lane(lane 2〜28、matrix semantic、test-rt)は implementation commit `eb22b37a` の working tree 内容で実行した。evidence rows 内の `synvelis_sha` は `eb22b37ae46f` で一致する。evidence/docs commit は `crates/**`・`Cargo.*`・`mise.toml`・workflow を変更しない docs/evidence-only commit であり measurement surface diff はゼロである。fixed-point 問題(evidence commit が evidence 自身を含むため final head と rows 内 sha は一致しない)はこの構造の正直な帰結であり、一致を偽造していない。

検証用 exact command: `git diff eb22b37ae46fbaf8727310a72a74e7b1b3575cd0 <final-head> -- crates/ Cargo.toml Cargo.lock mise.toml mise.ci.toml .github/` が空であること。

## main 取り込み

最終検証前に `git fetch origin main` を実行し、origin/main は base `c251db23` から動いていないことを確認した。merge 不要、混在 SHA なし。

## fmt mirror 同一性記録

- canonical lane 1 は dispatch worktree の長 path により `os error 206` で InfrastructureFailure(raw log `lane-logs/lane01-fmt-check.log`)。
- mirror worktree `G:/sv127s3fmt` は HEAD `c251db23a2bc0ed109ff3c95530ca8a0e88c80b7`(dispatch と同一)に作成し、変更 rs ファイルをコピーした。`git hash-object` 同一性:
  - `crates/synvelis-app/tests/tim03_l1_scheduled_negative.rs`: dispatch=mirror=`3a4755727762862faad48324669e078f418b7d0b`(fmt 適用後の最終形。最終 implementation commit 版とは hash が異なる可能性があるため、mirror fmt Pass は formatting 検査としての証拠であり product 意味論の証拠ではない)
  - `crates/synvelis-player/tests/tim03_process_boundary_rt.rs`: dispatch=mirror=`8bf3e9a50be1ddeeade53928e3e821a959419fe2`(コピー時点)
- mirror で `mise run fmt-check` exit 0(`lane-logs/lane01-fmt-check-mirror.log`)。mirror では実装・commit・push・evidence 生成を行っていない。完了後 `git worktree remove` で除去する。

## ruviform pin

`Cargo.lock` の ruviform resolved rev は `437aaa8ab81a23c92915573dcd56c50fbb817899`(#437aaa8a)であり、S3 は pin を変更していない。lane 11 `check-ruviform-rev` exit 0。
