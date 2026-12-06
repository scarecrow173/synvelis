# fmt-check canonical failure と mirror 検証

## 結論

post-merge measurement HEAD `df38545fbd1755dbb6cc64810aa492a338d78a7f` で、canonical `mise run fmt-check` は Dispatch worktree の長い path 上で Windows `os error 206` により exit 1 となり、rustfmt がソースを検査する前に終了した。この失敗は product の format 違反ではなく `InfrastructureFailure` として分類する。事前承認済みの短パス mirror-worktree `G:/sv127s2fmt` では、HEAD と tracked diff の同一性を確認したうえで `mise run fmt-check` が exit 0 だった。したがって fmt-check lane の product verdict は mirror 実行に基づく `Pass` とする。

round-2 の途中では pre-merge HEAD `c2e04a6f5010f83f918e087e9de5ee5d5334093e` でも同じ手順を一度確認したが、最新 main 取込後の measurement HEAD を正本とするため、pre-merge 側の log は `lane-logs/superseded-c2e04a6/` に退避した。現行 verdict には使わない。

## canonical 実行

- command: `mise run fmt-check`
- path: `G:/orca/workspaces/synvelis/sv127-tim03-s2`
- HEAD: `df38545fbd1755dbb6cc64810aa492a338d78a7f`
- exit code: 1
- 最初の失敗: `ファイル名または拡張子が長すぎます。 (os error 206)`
- raw log: `lane-logs/lane01-fmt-check.log`
- verdict 分類: `InfrastructureFailure`

canonical log の start status には、直前の pre-merge lane 実行が生成した tracked evidence diff が残っている。これは rustfmt の対象ではない evidence artifact であり、os error 206 はその有無に関係なく path 長で発生している。mirror の最終実行前には tracked evidence diffを HEAD へ戻し、後述の同一性照合を取り直した。

## mirror 実行

- command: `mise run fmt-check`
- path: `G:/sv127s2fmt`
- HEAD: `df38545fbd1755dbb6cc64810aa492a338d78a7f`
- exit code: 0
- raw log: `lane-logs/lane01-fmt-check-mirror.log`
- verdict: `Pass`

mirror では実装、commit、push、docs/evidence 生成を行わなかった。実行後、mirror 側に独自変更がないことを確認し、`git worktree remove --force` で除去した。

## 同一性照合

照合記録は `lane-logs/fmt-check-mirror-identity.txt` に保存した。照合時点で Dispatch worktree と mirror はどちらも HEAD `df38545fbd1755dbb6cc64810aa492a338d78a7f` であり、tracked diff hash と staged diff hash は両方とも空 diff の hash `e69de29bb2d1d6434b8b29ae775ad8c2e48c5391` だった。lease 内 Rust source/test の `git hash-object` も両 tree で一致した。Dispatch worktree に残る `?? evidence/sv127/tim03-s2-scheduled-plan-control/` は round-2 の untracked evidence であり、tracked product diff ではない。

## 補助証拠との区別

round-2 の fmt-check verdict は direct `rustfmt` や `mise run fmt` の成功に依存しない。canonical command のみを使い、direct attempt の InfrastructureFailure と、同一性を確認した mirror での Pass を分けて記録した。

## round-3 maintenance

round-3 では Coordinator の比例選別に従い、fmt-check lane は再実行せず round-2 の canonical InfrastructureFailure/mirror Pass evidence を維持する。round-3 measurement HEAD は `a1046154b2e552be8dd92d9d488b50fec078580a`、lane 1 evidence SHA は `df38545fbd1755dbb6cc64810aa492a338d78a7f` であり、mixed SHA として `lane-ledger-round3.md` に明示する。
