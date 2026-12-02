# TIM-03 full fault matrix / fault timing の実 ABI 検証

Windows の production composition/routing/control 経路で、implementation SHA `84760350280655de6c0646f56e243d920285531c` で locked ruviform `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` の実 VST3/CLAP `test_fault` を dedicated out-of-process isolation に置き、9 mode × 2 ABI を測定した。fault arming は `ProjectOp::AddParameterTarget` / `AddAutomationLane` / `WriteAutomationRegion` と `SessionRoutingEngine::control_apply_transport` の production surface のみを通し、direct endpoint injection、runner bypass、caller-supplied `TransportInfo`、child argv/env による武装は使っていない。Refs #127。

## 結果

`mise run test-tim03-fault-isolation` は 18 件全件を `--ignored` gate を外して実走し、cargo test として 18 passed / 0 failed / 0 ignored であった。mode verdict は次のとおり。

| mode | CLAP | VST3 | oracle |
| --- | --- | --- | --- |
| none | Pass | Pass | failure notification がないこと |
| abort | Pass | Pass | typed `HostNotification::InstanceFailed`、parent survival |
| exit | Pass | Pass | typed failure notification と fixture 選択 exit code 42 |
| hang | Pass | Pass | production report drain 経由の bounded timeout convergence |
| error | Unsupported | Unsupported | fixture は defined process error を返すが、locked bridge/Synvelis production graph が `ProcessResult.status` を production-facing rejection surface へ公開しない |
| rt_alloc | Pass | Pass | fault processor output probe で marker 200.0 を観測 |
| bad_time | Pass | Unsupported | CLAP は production report drain の parameter output report を観測。VST3 は infinite tail/status のみで production surface から観測不能 |
| invalid | Pass | Pass | fault processor output probe で両 channel NaN を観測 |
| permission_denied | Pass | Pass | production state composition の ad-hoc capture が `HostError::PermissionDenied` を返すことを観測。TIM-04 の state 品質は主張しない |

rt_alloc/invalid の mode effect は block granularity で、automation ledger の `call_start=1024` / `frame_offset=128` が expected physical frame 1152 を再構成し、2 block の L1 lookahead 後の block 1536 で mode marker/NaN を観測した。frame accuracy は ledger の automation delivery に限定し、mode effect 自体を frame-exact と主張していない。

独立 gain chain は master mix ではなく `SemanticSignalEntityRef::Processor` / `Output` / `SubscriptionKind::Pcm` の semantic probe で観測し、fault output に汚染されない position で input `±0.25` × gain `0.75` の `±0.1875` を block 3–5 で確認した。runner/fixture/staged fixture path と SHA-256、parent survival、post-fault control liveness、bounded teardown、audio counters は [JSONL](tim03-l1-fault-isolation.jsonl) に記録した。bundled abort は shared-child fan-out を dedicated isolation と混同しないため両 ABI で NotRun のままである。

## canonical verification

[canonical-verification.jsonl](canonical-verification.jsonl) を参照。`mise run fmt-check` は Windows path length の `os error 206` で InfrastructureFailure であり、代替 Pass にしていない。補助証拠として `cargo fmt -p synvelis-app` を実行した。残る 7 lane は exit code 0 であり、`lint synvelis-app` は修正後に再実行して Pass である。統合検証は merge 後 main SHA の CI であり、このローカル結果を統合 acceptance に昇格しない。
