# sv122 CTL-02 channel conversion oracle verification

## Scope

- Task: synvelis#122 CTL-02 channel conversion oracle soundness round1
- Branch: `fix/122-ctl02-channel-conversion-oracle`
- Base SHA: `3c41380399a3da45545922b1289a42bc4c9c6722`（検証前に取り込んだ最新 `origin/main`）
- Target SHA: `f856d64147024188ad693268fb3273f621628b69`（docs 更新を含む検証時点 head。evidence 更新 commit 自体は検証対象に含められない）
- Implementation SHA: `f6aa43e9e3de5fb033ecdd60b577609596d0df2c`、merge SHA: `f856d64147024188ad693268fb3273f621628b69`
- OS/Arch: Windows NT 10.0.26300 x86_64 (MINGW64)
- Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- ruviform resolved rev: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- Canonical verification entrypoint: mise tasks。direct cargo/scoped fmt は補助証拠（canonical = mise）として区別する。
- 対象は headless `synvelis-project` persistence/routing contract。GUI-L2、EXT-L3、実 plugin ABI、AudioLens、2Window、Realtime/Offline、3OS はこの slice の範囲外。

## Adopted contract

channel count/index の新しい製品上限は導入せず、persisted model の full `u32` shape rule を全経路で使う。central persisted shape oracle が conversion validity の唯一の権威であり、ruviform-graph projection は direction/domain/multiplicity/cycle など構造検査だけに使う。ruviform の 32bit speaker mask と `(u16, u16)` channel map は full-width conversion を lossless に表現できないため、count/index を黙って clamp/truncate せず、channel map projection 自体を行わない。

zero channel は conversion を表現できない。0ch 同士で map を持たない connection は shape 上 valid、0ch を含む conversion は invalid である。この判定は runtime lowering が zero-channel signal を処理できることを意味しない。

## Oracle matrix verdicts

| matrix | verdict | evidence |
| --- | --- | --- |
| central persisted oracle: mismatch + no map、empty、wrong length、out-of-range source index | Pass | `central_oracle_rejects_every_malformed_persisted_conversion_shape` |
| central oracle: disabled connection に同じ invariant を適用 | Pass | `central_oracle_applies_conversion_shape_to_disabled_connections` |
| central oracle: mono→stereo fold `[0, 0]`、same-layout swap `[1, 0]`、duplicate entries を accept | Pass | `central_oracle_accepts_fold_and_same_layout_swap_shapes` |
| routing transaction: mismatch + no map / unapproved map は `routing-requires-decision`、malformed map は `routing-unsupported-map` | Pass | `routing_transaction_preserves_consent_classification_and_reject_atomicity` |
| routing transaction: 31/32/33 channel 周辺の upper-valid index、33ch→34ch fold `vec![32; 34]` | Pass | `routing_transaction_accepts_upper_valid_wide_channel_maps` |
| transaction/direct/save-load: `u16::MAX` を超える source index を持つ shape-valid wide map の verdict 一致 | Pass | `wide_valid_conversion_verdict_is_consistent_across_write_paths` |
| transaction/direct/save-load: wide malformed/mismatch verdict、typed error、atomicity、load reject の一致 | Pass | `wide_invalid_conversion_verdicts_remain_typed_atomic_and_load_rejected` |
| zero-channel edge: 0ch同士 map なし accept、0ch を含む conversion reject、projection placeholder は verdict を決めない | Pass | `zero_channel_contract_is_explicit_at_the_project_shape_boundary` |
| routing transaction: approved valid map commit/persist | Pass | `approved_valid_map_round_trips_save_load_without_loss_or_reordering` |
| direct `AddConnection`: malformed/mismatch reject と atomicity | Pass | `direct_add_connection_rejects_malformed_conversion_atomically` |
| direct `SetConnectionChannelMap`: malformed/mismatch reject と atomicity | Pass | `direct_set_connection_channel_map_rejects_malformed_conversion_atomically` |
| save/load: valid map round-trip、malformed current snapshot reject、silent repair なし、live state 保持 | Pass | `approved_valid_map_round_trips_save_load_without_loss_or_reordering`、`load_rejects_malformed_current_snapshots_without_repair_or_live_state_loss` |
| migration: conversion map を発明しない | Pass | `migration_does_not_invent_channel_conversion_maps` |
| failed op が undo stack に乗らない behavioral atomicity | Pass | `failed_channel_map_edit_does_not_push_an_undo_step` |
| sf_02 consent matrix / ctl_02 persistence / sf_xr_01 cross-gate 非回帰 | Pass | 下記 canonical lanes。SF-02 追加強化は不要と判断し、wide matrix は CTL-02 に集約した |

## Canonical command results

| command | exit | verdict | result |
| --- | ---: | --- | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure | cargo fmt --all startup failed with Windows os error 206 before rustfmt diagnostics; not counted as a formatting pass or product failure |
| `mise exec -- cargo fmt -p synvelis-project -- --check` | 0 | Pass（補助証拠） | scoped package rustfmt check |
| `mise run check synvelis-project` | 0 | Pass | exit 0 |
| `mise run lint synvelis-project` | 0 | Pass | exit 0 |
| `mise run test synvelis-project --test ctl02_channel_conversion_oracle` | 0 | Pass | 14 passed / 0 failed / 0 ignored across 1 test result entries |
| `mise run test synvelis-project --test sf_02` | 0 | Pass | 16 passed / 0 failed / 0 ignored across 1 test result entries |
| `mise run test synvelis-project --test ctl_02` | 0 | Pass | 27 passed / 0 failed / 0 ignored across 1 test result entries |
| `mise run test synvelis-project` | 0 | Pass | 775 passed / 0 failed / 3 ignored across 71 test result entries |
| `mise run test synvelis-player --test sf_xr_01` | 0 | Pass | 2 passed / 0 failed / 0 ignored across 1 test result entries |
| `mise run test-rt` | 0 | Pass | 193 passed / 0 failed / 14 ignored across 393 test result entries |
| `mise run check-headless-deps` | 0 | Pass | check-headless-deps: no GUI framework deps in 12 headless crates |

Machine-readable lane records are in `verification.jsonl`.

## Able-to-fail mutation evidence

wide-channel acceptance を壊す mutant（`mutation-wide-channel-rejection.diff`）を一時適用し、`mise run test synvelis-project --test ctl02_channel_conversion_oracle` を実行した。mutant は generic validation で 32 を超える channel port を `routing-unsupported-map` として拒否する。結果は mutant rejecting ports above 32 channels in generic validation produced 11 passed / 3 failed; post-revert oracle lane passed 14/14（`mutation-wide-channel-rejection.log`）。mutant 復帰後の `routing_tx.rs` は byte-identical で、post-revert lane は exit 0（`postrevert-ctl02-oracle.log`）。

## Acceptance criteria mapping

- AC1（Strip/Send parameter authority、Send failure atomicity）: **非回帰確認のみ**。既存 ctl_02 persistence/send tests が 27/27 Pass。本 slice は AC1 完了を主張しない。
- AC2（誤配送ゼロ、Pending/Blocked/Observed 表示分離）: **NotRun / 範囲外**。実 plugin binding、SourceMap/ControlTrace、graph generation、GUI surfacing は変更していない。
- AC3（Channel mismatch は承認待ち、未承認で DSP conversion なし）: **project-layer partial Pass**。persisted oracle、transaction consent classification、direct op fail-closed、save/load round-trip、wide channel verdict 一致を検証した。mixed-layout DSP conversion、GUI approval flow、Realtime/Offline/2Window、AudioLens の最終受入は NotRun/Deferred。

## pstack Verification

- Runtime Verification: **Pass（実行した headless OS-L1 scope）**。production API 経由の oracle matrix、sf_02/ctl_02/sf_xr_01 非回帰、package-wide project tests、`test-rt`、headless dependency boundary が exit 0。`fmt-check` は InfrastructureFailure であり Pass に計上しない。check/lint/headless-deps は static/boundary evidence であり runtime proof へ昇格しない。
- Formal Verification: **NotRun / NotApplicable**。本 slice は Kani/TLA+/model checking/proof artifact や新規 formal proof target を追加していない。canonical tests は executable oracle であり formal proof とは主張しない。既存 gateway/recording proof lane の結果を本 slice の証明へ転用しない。
- Able-to-fail mutation: **Detected**。wide-channel rejection mutant が targeted oracle suite で検出され、復帰後 lane が Pass。
- pstack session subagent review: **NotRun**。Dispatch が helper worker/sub-dispatch を認めず、単一 worker で実装・検証したため。未実行を実行済みにはしない。

## Non-target gates

GUI-L2、EXT-L3、実 plugin ABI/OS、AudioLens、2Window、Realtime/Offline、DSP 音声出力、macOS/Linux、provisioned runner の最終受入は **NotRun/Deferred**。headless Pass をそれらの Pass に転用しない。

## Notes

- docs index（`docs/**/README.md`）は Worker が触らない。Coordinator が統合時に整備する。
- ローカル検証は変更範囲の検証であり、統合検証は merge 後 main SHA に対する必須 CI 結果で確認する。
- `fmt-check` の os error 206 は Windows path/argv 長に起因する起動失敗であり、scoped package fmt の Pass と区別する。
