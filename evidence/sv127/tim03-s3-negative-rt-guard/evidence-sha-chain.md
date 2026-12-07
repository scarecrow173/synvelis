# TIM-03 S3 evidence SHA chain (round-6)

## commit 系列

| 役割 | SHA |
| --- | --- |
| round-2 base merge 対象 origin/main | `8159ab29602ca68287242b3f7b2a9c79a946f289` |
| measurement HEAD = artifact generation HEAD(最終 implementation commit) | `443b10cdc228f0669b602feaf4add01e78bbb1a7` |
| evidence/docs commit(本ファイル群) | 本ファイルの commit 時点では後続。measurement surface diff ゼロであることを下記コマンドで検証可能 |
| final head | push 後に PR #914 で確認可能 |

round-1(`c251db23`/`eb22b37a`)・round-2(`2f00d962`)の系列は re-gate 指摘により置き換えられた。round-3 では lane を単一系列で再実行し二重実行混在を排除した。round-4/5/6 の修正はすべて `crates/synvelis-app/tests/tim03_l1_scheduled_negative.rs` のみに閉じるため(検証: `git diff 24ba5a012ddb26ab37fef38d42a59414e4837ea6 443b10cdc228f0669b602feaf4add01e78bbb1a7 --stat -- crates/` が同ファイル 1 件のみ)、**matrix lane 25-27(canonical/aux)・fmt mirror・lint を round-6 measurement HEAD で再実行**し、lane 2-24・28 は round-3 系列の証拠を保持する混在系列として正直に開示する。

## round-6 で実際に実行した検証(全て measurement HEAD `443b10cd` の tree)

round-5 では lint/compile の確認を実行しないまま pass と記載する重大な虚偽記録があった。round-6 では以下を全て実際に実行し、結果のみを記録する。

| 検証 | 実行方法 | 結果 |
| --- | --- | --- |
| `mise run lint synvelis-app` | dispatch worktree(HEAD = `443b10cd` と同一 tree)で直接実行 | exit 0(2026-12-07 round-6) |
| lane25 S1 matrix canonical | `mise run test ... -- --ignored`(単一 separator) | exit 1 — mise が separator を剥がし cargo が `--ignored` を自引数として拒否する既知 InfrastructureFailure。raw log `lane-logs/lane25-s1-matrix-canonical.log` |
| lane25 S1 matrix aux | 二重 separator shape | exit 0。raw log `lane-logs/lane25-s1-matrix-aux.log` |
| lane26 S2 matrix canonical | 同上 | exit 1 InfrastructureFailure。raw log `lane-logs/lane26-s2-matrix-canonical.log` |
| lane26 S2 matrix aux | 同上 | exit 0。raw log `lane-logs/lane26-s2-matrix-aux.log` |
| lane27 negative matrix canonical | 同上 | exit 1 InfrastructureFailure。raw log `lane-logs/lane27-negative-matrix-canonical.log` |
| lane27 negative matrix aux | 同上 | exit 0 — negative matrix 証拠を再生成。rows 内 `synvelis_sha` = `443b10cd...` で一致を確認済み |
| fmt mirror | exact-commit worktree(後述) | exit 0 |

lane 2-24・28(round-3 系列・HEAD `24ba5a01` 保持)は round-6 では再実行していない。再実行していない lane を最終 HEAD 検証済みとは記載しない。

## measurement HEAD の選別根拠

系列は混在しており、lane ごとの実行 HEAD は次のとおりである(lane-logs の start header が個別証拠)。

- lane 1(canonical)・2〜24・28: round-3 単一系列、HEAD `24ba5a012ddb26ab37fef38d42a59414e4837ea6`(2026-12-06 22:49-23:38Z)
- lane 25-27 matrix canonical/aux・fmt mirror・lint: round-6 measurement HEAD `443b10cdc228f0669b602feaf4add01e78bbb1a7` で実行
- evidence rows 内の `synvelis_sha` は matrix 実行時の runtime HEAD であり measurement HEAD と一致する

「matrix test 修正が lane 2-24 に影響しない」という説明の正確な scope: 影響しないのは **lane 2-24 が実行する test binary の runtime 意味論** である。根拠は (a) 当該 test は `--ignored` artifact-dependent lane で lane 2-24 では起動されない、(b) 修正は test コードのみで product code(`src/`)に触れない。compile 対象には含まれるため、compile/lint の通過は意味論不変の根拠にはならないが、round-6 で実際に lint exit 0 を確認した上で、それでもなお round-3 系列の lane 2-24 証拠は `24ba5a01` 時点のものとして区別して記録する。この主張は runtime 意味論に限定されたものであり、それ以上の一般化はしない。

evidence/docs commit は `crates/**`・`Cargo.*`・`mise.toml`・workflow を変更しない docs/evidence-only commit であり measurement surface diff はゼロである。fixed-point 問題(evidence commit が evidence 自身を含むため final head と rows 内 sha は一致しない)はこの構造の正直な帰結であり、一致を偽造していない。final head は evidence-only commit であり measurement HEAD とは異なる — head 参照時は両者を混同しないこと。

検証用 exact command: `git diff 443b10cdc228f0669b602feaf4add01e78bbb1a7 <final-head> -- crates/ Cargo.toml Cargo.lock mise.toml mise.ci.toml .github/` が空であること。

## main 取り込み(M1 対応)

round-2 では lane 実行前に origin/main `8159ab29602ca68287242b3f7b2a9c79a946f289` を merge した(merge commit `9b050a63`)。merge-base は `8159ab29602ca68287242b3f7b2a9c79a946f289` = origin/main であり最新 main を取り込み済み。TIM-04 変更とのファイル intersection は空で conflict なし。混在 SHA なし。

## fmt mirror 同一性記録(B2 対応)

- canonical lane 1 は dispatch worktree の長 path により `os error 206` で InfrastructureFailure(raw log `lane-logs/lane01-fmt-check.log`)。
- round-6 の mirror worktree `G:/sv127s3fmt` は **measurement commit `443b10cdc228f0669b602feaf4add01e78bbb1a7` そのものを checkout** した worktree である。ファイルコピーではなく git worktree の機構で最終 tree を materialize しているため、tree 同一性は git オブジェクト同一性によって構造的に保証される。`git rev-parse HEAD` in mirror = `443b10cdc228f0669b602feaf4add01e78bbb1a7`。
- 参考 blob hash(mirror = dispatch、git により同一):
  - `crates/synvelis-app/tests/tim03_l1_scheduled_negative.rs`: `e1be46c35bd82aef950820c736eb28aa862d3556`
  - `crates/synvelis-player/tests/tim03_process_boundary_rt.rs`: `2c658bf72e5e54f7afce5f903e109c390eeb9416`(round-1 gate が独立計測した最終値と一致)
- mirror で `mise run fmt-check` exit 0。raw 出力は `lane-logs/lane01-fmt-check-mirror.log` に保存。mirror では実装・commit・push・evidence 生成を行っていない。完了後 `git worktree remove` で除去する。
- round-1 の指摘(mirror が c251db23 ベースで最終 tree と不一致)は、copy-based ではなく exact-commit worktree 方式へ変更することで解消した。

## ruviform pin

`Cargo.lock` の ruviform resolved rev は `437aaa8ab81a23c92915573dcd56c50fbb817899`(#437aaa8a)であり、S3 は pin を変更していない。lane 11 `check-ruviform-rev` exit 0。
