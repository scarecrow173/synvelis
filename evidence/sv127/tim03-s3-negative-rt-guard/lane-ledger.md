# TIM-03 S3 lane ledger

OS: windows / arch: x86_64。実行時 HEAD は全 lane で `eb22b37ae46fbaf8727310a72a74e7b1b3575cd0`(implementation commit)。working tree は当該 commit と同一であり、以後の commit は evidence/docs のみ。raw log は `lane-logs/` 配下。

| lane | canonical command | exit | verdict | log | 備考 |
| --- | --- | --- | --- | --- | --- |
| 1 | `mise run fmt-check` | 1/mirror:0 | InfrastructureFailure(canonical) / Pass(mirror) | lane-logs/lane01-fmt-check.log | canonical は os error 206 で InfrastructureFailure。mirror worktree(G:/sv127s3fmt)で exit 0・Pass。同一性記録は evidence-sha-chain.md |
| 2 | `mise run check synvelis-player` | 0 | Pass | lane-logs/lane02-check-player.log |  |
| 3 | `mise run check synvelis-app` | 0 | Pass | lane-logs/lane03-check-app.log |  |
| 4 | `mise run lint synvelis-player` | 0 | Pass | lane-logs/lane04-lint-player.log |  |
| 5 | `mise run lint synvelis-app` | 0 | Pass | lane-logs/lane05-lint-app.log |  |
| 6 | `mise run test synvelis-player` | 0 | Pass | lane-logs/lane06-test-player.log |  |
| 7 | `mise run test synvelis-app` | 0 | Pass | lane-logs/lane07-test-app.log |  |
| 8 | `mise run test-rt` | 0 | Pass | lane-logs/lane08-test-rt.log |  |
| 9 | `mise run test-msrv` | 0 | Pass | lane-logs/lane09-test-msrv.log | MSRV compile/test 非回帰 |
| 10 | `mise run check-headless-deps` | 0 | Pass | lane-logs/lane10-check-headless-deps.log |  |
| 11 | `mise run check-ruviform-rev` | 0 | Pass | lane-logs/lane11-check-ruviform-rev.log |  |
| 12 | `mise run build synvelis-plugin-test-l1-runner` | 0 | Pass | lane-logs/lane12-build-runner.log | log は本 ledger 作成時に個別保存されていない場合 runner 出力を参照 |
| 13 | `mise run test-tim03-l1` | 0 | Pass | lane-logs/lane13-tim03-l1.log |  |
| 14 | `mise run test-tim03-transport` | 0 | Pass | lane-logs/lane14-tim03-transport.log |  |
| 15 | `mise run test-tim03-stateful-boundary` | 0 | Pass | lane-logs/lane15-tim03-stateful-boundary.log |  |
| 16 | `mise run test-tim03-fault-isolation` | 0 | Pass | lane-logs/lane16-tim03-fault-isolation.log |  |
| 17 | `mise run test-tim03-automation-frame-matrix` | 0 | Pass | lane-logs/lane17-tim03-automation-frame-matrix.log |  |
| 18 | `mise run test-tim03-capability-matrix` | 0 | Pass | lane-logs/lane18-tim03-capability-matrix.log |  |
| 19 | `mise run test-tim03-loop-automation-coexistence` | 0 | Pass | lane-logs/lane19-tim03-loop-automation-coexistence.log |  |
| 20 | `mise run test-tim03-instrument-transport` | 0 | Pass | lane-logs/lane20-tim03-instrument-transport.log |  |
| 21 | `mise run test-tim03-production-transport` | 0 | Pass | lane-logs/lane21-tim03-production-transport.log |  |
| 22 | `mise run test-tim03-dynamic-musical-transport` | 0 | Pass | lane-logs/lane22-tim03-dynamic-musical-transport.log |  |
| 23 | `mise run test-tim03-frame-boundary-matrix` | 0 | Pass | lane-logs/lane23-tim03-frame-boundary-matrix.log |  |
| 24 | `mise run test-pc-c4-l1` | 0 | Pass | lane-logs/lane24-pc-c4-l1.log |  |
| 25 | `mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- --ignored --test-threads=1 --nocapture` | 1 | InfrastructureFailure | lane-logs/lane25-s1-matrix-canonical.log | canonical separator InfrastructureFailure。semantic aux(doubled-separator)exit 0: rows 35/pass 29 per format |
| 26 | `mise run test synvelis-app --test tim03_l1_scheduled_plan_install -- --ignored --test-threads=1 --nocapture` | 1 | InfrastructureFailure | lane-logs/lane26-s2-matrix-canonical.log | canonical separator InfrastructureFailure。semantic aux exit 0: rows 77/pass 54 per format(S2 baseline と一致) |
| 27 | `mise run test synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture` | 1 | InfrastructureFailure | lane-logs/lane27-negative-matrix-canonical.log | canonical separator InfrastructureFailure。semantic doubled-separator exit 0: rows 22/pass 12 per format |
| 28 | `mise exec -- prek run --all-files` | 1 | Fail(scope外 pre-existing) | lane-logs/lane28-prek.log | 補助証拠(canonical=mise ではない)。lease 外 sv101 evidence EOF による pre-existing fail。lease 内ファイルは全 hook pass。hook による lease 外変更は revert 済み |
