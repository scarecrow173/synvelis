# TIM-03 S3 evidence SHA chain (round-3)

## commit 系列

| 役割 | SHA |
| --- | --- |
| round-2 base merge 対象 origin/main | `8159ab29602ca68287242b3f7b2a9c79a946f289` |
| measurement HEAD = artifact generation HEAD(最終 implementation commit) | `88a4717a948ada1f1505bd2a0ae20ae665100c7f` |
| evidence/docs commit(本ファイル群) | 本ファイルの commit 時点では後続。measurement surface diff ゼロであることを下記コマンドで検証可能 |
| final head | push 後に PR #914 で確認可能 |

round-1(`c251db23`/`eb22b37a`)・round-2(`2f00d962`)の系列は re-gate 指摘により置き換えられた。round-3 では lane を単一系列で再実行し二重実行混在を排除した。round-4 では B1-r3(schedule-late oracle)修正が matrix test file のみに閉じるため、**matrix lane(canonical/aux)と fmt mirror のみを最終 HEAD で再実行**し、lane 2-24 は round-3 系列の証拠を保持する。変更は `--ignored` artifact-dependent matrix test に閉じ、lane 2-24 の測定 surface に影響しないが、系列混在として正直に開示する。

## measurement HEAD の選別根拠

全 lane(lane 2〜28、matrix semantic、test-rt)は implementation commit `88a4717a948ada1f1505bd2a0ae20ae665100c7f` の working tree 内容で実行した。evidence rows 内の `synvelis_sha` は `88a4717a948a` で一致する。evidence/docs commit は `crates/**`・`Cargo.*`・`mise.toml`・workflow を変更しない docs/evidence-only commit であり measurement surface diff はゼロである。fixed-point 問題(evidence commit が evidence 自身を含むため final head と rows 内 sha は一致しない)はこの構造の正直な帰結であり、一致を偽造していない。

検証用 exact command: `git diff 88a4717a948ada1f1505bd2a0ae20ae665100c7f <final-head> -- crates/ Cargo.toml Cargo.lock mise.toml mise.ci.toml .github/` が空であること。

## main 取り込み(M1 対応)

round-2 では lane 実行前に origin/main `8159ab29602ca68287242b3f7b2a9c79a946f289` を merge した(merge commit `9b050a63`)。merge-base は `8159ab29602ca68287242b3f7b2a9c79a946f289` = origin/main であり最新 main を取り込み済み。TIM-04 変更とのファイル intersection は空で conflict なし。混在 SHA なし。

## fmt mirror 同一性記録(B2 対応)

- canonical lane 1 は dispatch worktree の長 path により `os error 206` で InfrastructureFailure(raw log `lane-logs/lane01-fmt-check.log`)。
- round-2 の mirror worktree `G:/sv127s3fmt` は **implementation commit `88a4717a948ada1f1505bd2a0ae20ae665100c7f` そのものを checkout** した worktree である。ファイルコピーではなく git worktree の機構で最終 tree を materialize しているため、tree 同一性は git オブジェクト同一性によって構造的に保証される。`git rev-parse HEAD` in mirror = `88a4717a948ada1f1505bd2a0ae20ae665100c7f`。
- 参考 blob hash(mirror = dispatch、git により同一):
  - `crates/synvelis-app/tests/tim03_l1_scheduled_negative.rs`: `2532e250fa9a8951f9a3bbef373b68e93e4e2c2b`
  - `crates/synvelis-player/tests/tim03_process_boundary_rt.rs`: `2c658bf72e5e54f7afce5f903e109c390eeb9416`(round-1 gate が独立計測した最終値と一致)
- mirror で `mise run fmt-check` exit 0。raw 出力は `lane-logs/lane01-fmt-check-mirror.log` に保存。mirror では実装・commit・push・evidence 生成を行っていない。完了後 `git worktree remove` で除去する。
- round-1 の指摘(mirror が c251db23 ベースで最終 tree と不一致)は、copy-based ではなく exact-commit worktree 方式へ変更することで解消した。

## ruviform pin

`Cargo.lock` の ruviform resolved rev は `437aaa8ab81a23c92915573dcd56c50fbb817899`(#437aaa8a)であり、S3 は pin を変更していない。lane 11 `check-ruviform-rev` exit 0。
