# TIM-03 S3 evidence SHA chain (round-3)

## commit 系列

| 役割 | SHA |
| --- | --- |
| round-2 base merge 対象 origin/main | `8159ab29602ca68287242b3f7b2a9c79a946f289` |
| measurement HEAD = artifact generation HEAD(最終 implementation commit) | `e65c8193b125d271445b6ae0fc3ffc0a18466a06` |
| evidence/docs commit(本ファイル群) | 本ファイルの commit 時点では後続。measurement surface diff ゼロであることを下記コマンドで検証可能 |
| final head | push 後に PR #914 で確認可能 |

round-1(`c251db23`/`eb22b37a`)・round-2(`2f00d962`)の系列は re-gate 指摘により置き換えられた。round-3 では lane を単一系列で再実行し二重実行混在を排除した。round-4 では B1-r3(schedule-late oracle)修正が matrix test file のみに閉じるため、**matrix lane(canonical/aux)と fmt mirror のみを最終 HEAD で再実行**し、lane 2-24 は round-3 系列の証拠を保持する。変更は `--ignored` artifact-dependent matrix test に閉じ、lane 2-24 の測定 surface に影響しないが、系列混在として正直に開示する。

## measurement HEAD の選別根拠

系列は混在しており、lane ごとの実行 HEAD は次のとおりである(lane-logs の start header が個別証拠)。

- lane 1〜26・28: round-3 単一系列、HEAD `24ba5a012ddb26ab37fef38d42a59414e4837ea6`(2026-12-06 22:49-23:38Z)
- lane 27 matrix canonical/aux と fmt mirror: round-4/round-5 の matrix test 修正後 HEAD で再実行(round-5 最終は表の measurement HEAD)。round-4/5 の修正は `crates/synvelis-app/tests/tim03_l1_scheduled_negative.rs` のみに閉じる
- evidence rows 内の `synvelis_sha` は matrix 実行時の runtime HEAD であり measurement HEAD と一致する

「matrix test 修正が lane 2-24 に影響しない」という説明の正確な scope: 影響しないのは **lane 2-24 が実行する test binary の runtime 意味論** である。根拠は (a) 当該 test は `--ignored` artifact-dependent lane で lane 2-24 では起動されない、(b) 修正は test コードのみで product code(`src/`)に触れない、(c) ただし lane05 lint/lane07 test-app の compile 対象には含まれるため、round-5 最終 HEAD での lint pass と compile pass は個別に確認した。compile 時点の差分は runtime 意味論を変えない、という限定付きの主張であり、それ以上の一般化はしない。

evidence/docs commit は `crates/**`・`Cargo.*`・`mise.toml`・workflow を変更しない docs/evidence-only commit であり measurement surface diff はゼロである。fixed-point 問題(evidence commit が evidence 自身を含むため final head と rows 内 sha は一致しない)はこの構造の正直な帰結であり、一致を偽造していない。final head は evidence-only commit であり measurement HEAD とは異なる — head 参照時は両者を混同しないこと。

検証用 exact command: `git diff <measurement-head> <final-head> -- crates/ Cargo.toml Cargo.lock mise.toml mise.ci.toml .github/` が空であること。

## main 取り込み(M1 対応)

round-2 では lane 実行前に origin/main `8159ab29602ca68287242b3f7b2a9c79a946f289` を merge した(merge commit `9b050a63`)。merge-base は `8159ab29602ca68287242b3f7b2a9c79a946f289` = origin/main であり最新 main を取り込み済み。TIM-04 変更とのファイル intersection は空で conflict なし。混在 SHA なし。

## fmt mirror 同一性記録(B2 対応)

- canonical lane 1 は dispatch worktree の長 path により `os error 206` で InfrastructureFailure(raw log `lane-logs/lane01-fmt-check.log`)。
- round-2 の mirror worktree `G:/sv127s3fmt` は **implementation commit `88a4717a948ada1f1505bd2a0ae20ae665100c7f` そのものを checkout** した worktree である。ファイルコピーではなく git worktree の機構で最終 tree を materialize しているため、tree 同一性は git オブジェクト同一性によって構造的に保証される。`git rev-parse HEAD` in mirror = `88a4717a948ada1f1505bd2a0ae20ae665100c7f`。
- 参考 blob hash(mirror = dispatch、git により同一):
  - `crates/synvelis-app/tests/tim03_l1_scheduled_negative.rs`: `01d02381c22ef42c89f3784cff7d6cc62bd8d9c8`
  - `crates/synvelis-player/tests/tim03_process_boundary_rt.rs`: `2c658bf72e5e54f7afce5f903e109c390eeb9416`(round-1 gate が独立計測した最終値と一致)
- mirror で `mise run fmt-check` exit 0。raw 出力は `lane-logs/lane01-fmt-check-mirror.log` に保存。mirror では実装・commit・push・evidence 生成を行っていない。完了後 `git worktree remove` で除去する。
- round-1 の指摘(mirror が c251db23 ベースで最終 tree と不一致)は、copy-based ではなく exact-commit worktree 方式へ変更することで解消した。

## ruviform pin

`Cargo.lock` の ruviform resolved rev は `437aaa8ab81a23c92915573dcd56c50fbb817899`(#437aaa8a)であり、S3 は pin を変更していない。lane 11 `check-ruviform-rev` exit 0。
