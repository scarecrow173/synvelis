# sv122 CTL-02 channel conversion oracle verification

## Scope

- Task: synvelis#122 CTL-02 channel conversion oracle slice
- Branch: `fix/122-ctl02-channel-conversion-oracle`
- Base SHA: `c906f3c35b96d7382c2b79175bb18f6399ed8c64`（検証前に取り込んだ最新 `origin/main`）
- Target SHA: `0f65603da43bc2329359ac144d8968762e1a17c1`（implementation commit。後続 commit は docs/evidence のみ）
- OS/Arch: Windows NT 10.0.26300 x86_64 (`MINGW64`)
- Rust: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- ruviform resolved rev: `8ed7cd7dd8e5e42eb43fe9bc280ed77f1eabd677`
- Canonical verification entrypoint: mise tasks。direct cargo/scoped fmt は補助証拠（canonical = mise）として区別する。
- 対象は headless `synvelis-project` persistence/routing contract。GUI-L2、EXT-L3、実 plugin ABI、AudioLens、2Window、Realtime/Offline、3OS はこの slice の範囲外。

## Oracle matrix verdicts

| matrix | verdict | evidence |
| --- | --- | --- |
| central persisted oracle: mismatch + no map、empty、wrong length、out-of-range source index | Pass | `central_oracle_rejects_every_malformed_persisted_conversion_shape` |
| central oracle: disabled connection に同じ invariant を適用 | Pass | `central_oracle_applies_conversion_shape_to_disabled_connections` |
| central oracle: mono→stereo fold `[0, 0]`、same-layout swap `[1, 0]`、duplicate entries を accept | Pass | `central_oracle_accepts_fold_and_same_layout_swap_shapes` |
| routing transaction: mismatch + no map / unapproved map は `routing-requires-decision`、malformed map は `routing-unsupported-map` | Pass | `routing_transaction_preserves_consent_classification_and_reject_atomicity` |
| routing transaction: approved valid map commit/persist | Pass | `approved_valid_map_round_trips_save_load_without_loss_or_reordering` |
| direct `AddConnection`: malformed/mismatch reject と atomicity | Pass | `direct_add_connection_rejects_malformed_conversion_atomically` |
| direct `SetConnectionChannelMap`: malformed/mismatch reject と atomicity | Pass | `direct_set_connection_channel_map_rejects_malformed_conversion_atomically` |
| save/load: valid map round-trip、malformed current snapshot reject、silent repair なし、live state 保持 | Pass | `approved_valid_map_round_trips_save_load_without_loss_or_reordering`、`load_rejects_malformed_current_snapshots_without_repair_or_live_state_loss` |
| migration: conversion map を発明しない | Pass | `migration_does_not_invent_channel_conversion_maps` |
| failed op が undo stack に乗らない behavioral atomicity | Pass | `failed_channel_map_edit_does_not_push_an_undo_step` |
| sf_02 consent matrix / ctl_02 persistence / sf_xr_01 cross-gate 非回帰 | Pass | 下記 canonical lanes |

## Canonical command results

| command | exit | verdict | result |
| --- | ---: | --- | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure | `cargo fmt --all -- --check` が `ファイル名または拡張子が長すぎます。 (os error 206)` で rustfmt 診断前に終了。workspace 全体の all-package 起動に対する Windows path/argv 長の障害であり、変更差分の format violation ではない。raw output は `fmt-check.log`。 |
| `mise exec -- cargo fmt -p synvelis-project -- --check` | 0 | Pass（補助証拠） | 変更対象 package の rustfmt check。canonical lane の代替とはみなさない。 |
| `mise run check synvelis-project` | 0 | Pass | exit 0 |
| `mise run lint synvelis-project` | 0 | Pass | exit 0 |
| `mise run test synvelis-project --test ctl02_channel_conversion_oracle` | 0 | Pass | 10 passed / 0 failed |
| `mise run test synvelis-project --test sf_02` | 0 | Pass | 16 passed / 0 failed |
| `mise run test synvelis-project --test ctl_02` | 0 | Pass | 27 passed / 0 failed |
| `mise run test synvelis-project` | 0 | Pass | 761 passed / 0 failed / 3 ignored across 71 test result entries |
| `mise run test synvelis-player --test sf_xr_01` | 0 | Pass | 2 passed / 0 failed |
| `mise run test-rt` | 0 | Pass | 192 passed / 0 failed / 14 ignored across 391 test result entries |
| `mise run check-headless-deps` | 0 | Pass | check-headless-deps: no GUI framework deps in 12 headless crates |

Machine-readable lane records are in `verification.jsonl`.

## Able-to-fail mutation evidence

`validate_connection_channel_shape` の `MissingForMismatch` 条件を `false` へ変える mutant（`mutation-missing-for-mismatch.diff`）を一時適用し、`mise run test synvelis-project --test ctl02_channel_conversion_oracle` を実行した。結果は exit 101、4 passed / 6 failed で、central oracle、disabled connection、direct Add/Set、save/load、undo atomicity の各 test が mutant を検出した（`mutation-missing-for-mismatch.log`）。mutant 復帰後のファイル比較は byte-identical で、post-revert lane は exit 0、10 passed / 0 failed（`postrevert-ctl02-oracle.log`）。

## Acceptance criteria mapping

- AC1（Strip/Send parameter authority、Send failure atomicity）: **非回帰確認のみ**。既存 ctl_02 persistence/send tests が 27/27 Pass。本 slice は AC1 完了を主張しない。
- AC2（誤配送ゼロ、Pending/Blocked/Observed 表示分離）: **NotRun / 範囲外**。実 plugin binding、SourceMap/ControlTrace、graph generation、GUI surfacing は変更していない。
- AC3（Channel mismatch は承認待ち、未承認で DSP conversion なし）: **project-layer partial Pass**。persisted oracle、transaction consent classification、direct op fail-closed、save/load round-tripを検証した。mixed-layout DSP conversion、GUI approval flow、Realtime/Offline/2Window、AudioLens の最終受入は NotRun/Deferred。

## pstack Verification

- Runtime Verification: **Pass（実行した headless OS-L1 scope）**。production API 経由の oracle matrix、sf_02/ctl_02/sf_xr_01 非回帰、package-wide project tests、`test-rt`、headless dependency boundary が exit 0。`fmt-check` は InfrastructureFailure であり Pass に計上しない。check/lint/headless-deps は static/boundary evidence であり runtime proof へ昇格しない。
- Formal Verification: **NotRun / NotApplicable**。本 slice は Kani/TLA+/model checking/proof artifact や新規 formal proof target を追加していない。canonical tests は executable oracle であり formal proof とは主張しない。既存 gateway/recording proof lane の結果を本 slice の証明へ転用しない。
- Able-to-fail mutation: **Detected**。上記 mutant が targeted oracle suite で検出され、復帰後 lane が Pass。
- pstack session subagent review: **NotRun**。Dispatch が helper worker/sub-dispatch を認めず、単一 worker で実装・検証したため。未実行を実行済みにはしない。

## Non-target gates

GUI-L2、EXT-L3、実 plugin ABI/OS、AudioLens、2Window、Realtime/Offline、DSP 音声出力、macOS/Linux、provisioned runner の最終受入は **NotRun/Deferred**。headless Pass をそれらの Pass に転用しない。

## Notes

- docs index（`docs/**/README.md`）は Worker が触らない。Coordinator が統合時に整備する。
- ローカル検証は変更範囲の検証であり、統合検証は merge 後 main SHA に対する必須 CI 結果で確認する。
- open PR は read-only confirmation 時点で `#869`/`#870` が main 向けに open。これらの PR は read-only confirmation どおり確認だけを行い、本 slice の検証入力には使用していない。
