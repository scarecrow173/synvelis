# sv28 ruviform pin 437aaa8a rollback memo

- 記録日: 2026-12-06
- before pin: `543dced72218c93df510896a618024fe4eb80748`
- after pin / fixed target: `437aaa8ab81a23c92915573dcd56c50fbb817899`

## rollback 手順

uncommitted 状態で不採用になった場合の preferred rollback は、scoped `cargo update` で ruviform packages を before pin `543dced72218c93df510896a618024fe4eb80748` へ戻し、`mise run sync-ui-deps` と `mise run check-ruviform-rev` を再実行することである。未コミット作業に限り `git checkout -- Cargo.lock` を補助に使える。

push 後に rollback が必要になった場合は force push/history rewrite を行わず、revert PR または rollback PR にする。

## 採否と実行状況

rollback は NotRun（採用のため不要）。19/19 canonical lanes と 2/2 supporting gates候補のうち pin guard は exit 0 であり、rollback を必要とする失敗 lane、upstream/製品 regression、lease 外変更必要性、無関係 dependency drift、candidate drift、receipt/drain order regression は観測されなかった。最終 pre-commit gate の結果は validation summary に記録する。
