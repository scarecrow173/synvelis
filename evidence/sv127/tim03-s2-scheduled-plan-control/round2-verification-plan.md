# TIM-03 S2 round-2 検証計画

## 目的

round-2 は設計実装のやり直しではなく、round-1 で実装された S2 partial slice の証拠と工程を完結させる。設計実装ファイルは変更せず、canonical lane の実行結果、artifact evidence の SHA 関係、fmt-check の InfrastructureFailure 分離、mise test separator の disposition を記録する。

## measurement HEAD と lease

measurement HEAD は、最新 `origin/main` `a83479559b05b3596395ddcbbee404799eee709a` を取り込んだ merge commit `df38545fbd1755dbb6cc64810aa492a338d78a7f` とする。round-2 の開始時点では `c2e04a6f5010f83f918e087e9de5ee5d5334093e` を前提に lane を実行したが、Coordinator は共通契約を正本として最新 main の取り込みを指示した。main 差分は `crates/synvelis-player/src/plugin_state.rs`、project、render、gateway、CI workflow に及ぶため、判断がつかない lane は pre-merge 実測を使わず post-merge HEAD で再実行する。pre-merge の raw log は `lane-logs/superseded-c2e04a6/` に superseded として残し、現行 verdict には使わない。

round-2 の設計実装変更は行わない。evidence/docs-only commit で最終 HEAD が進む場合は、artifact generation HEAD から最終 HEAD までの measurement surface diff が空であることを別途確認する。

Coordinator は round-2 の lease 拡張として、`evidence/sv127/tim03-s1-arbitrary-interior-scheduling/` と `evidence/sv127/tim03-s2-scheduled-plan-install/` の JSONL 再生成を許可した。S1/S2 の JSONL は lane 25/26 の post-merge 再実行で採り直し、旧刻印 `44fcd7c9f6b2925bedfba0f775066254b321d089`、pre-merge 刻印 `c2e04a6f5010f83f918e087e9de5ee5d5334093e` との関係を `evidence-sha-chain.md` に記録する。

## lane 実行順と raw log 命名

lane 1 は canonical `mise run fmt-check` を先に実行し、Windows `os error 206` が再現したため、事前承認済みの短パス mirror-worktree `G:/sv127s2fmt` で同一性確認後に再実行した。lane 2 から lane 26 までは runner build を lane 12 に置く canonical 表の順序で順次実行する。lane 27 は evidence/docs を確定した最終 tree で実行する。

raw log は `lane-logs/<lane-id>.log`、exit code は `lane-logs/<lane-id>.exit`、metadata は `lane-logs/<lane-id>.meta` に保存する。canonical command と実 execution shape が異なる場合は、canonical command の log と補助 execution shape の logを分ける。

## separator の扱い

lane 25/26 では canonical command を最初に実行する。canonical mise shape が separator 剥がしで test 実行前に失敗した場合は、artifact matrix の semantic evidence を得るため、doubled-separator mise shape を試し、それも失敗した場合だけ direct cargo fallback を補助証拠として使う。canonical lane verdict と artifact matrix semantic verdict を混同しない。

## 判定原則

`Pass` は実コマンドが exit 0 で、artifact-dependent test が skip/ignored/artifact absent なしに実走した場合だけ使う。`timeout`、調査不能、skip は Pass にしない。`mise.toml` の separator 問題や Windows path 長のように product 以外の実行基盤が原因で canonical shape が成立しない場合は `InfrastructureFailure` とし、product verdict と分ける。

## round-3 follow-up main catch-up

re-gate round-2 B2 により、round-2 時点で最新だった `a8347955` 前提は superseded とする。round-3 では `origin/main` `a6c6ceeb` まで merge し、measurement HEAD `a1046154b2e552be8dd92d9d488b50fec078580a` で app/composition/reattach cone と workspace check/lint を再実行する。直交 laneは `df38545fbd1755dbb6cc64810aa492a338d78a7f` の実測を維持する mixed-SHA evidence とし、選別根拠は `round3-lane-selection.md`、lane 結果は `lane-ledger-round3.md` に記録する。
