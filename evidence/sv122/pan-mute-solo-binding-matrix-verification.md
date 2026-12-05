# sv122 AC1 Pan/Mute/Solo binding matrix verification

- 対象 base: main `8f0d71db7e0ebded0196fd54f043670f4be1b055`
- OS/Arch: Windows 11 x86_64 (MINGW64), rustc 1.99.1
- ruviform resolved rev: `29ee79587b4c80327e7a6532722a7a519a976c52`
- open PR 再確認: 0件

## narrow 判定

最新 main には endpoint write/readback/undo/redo/save/reload、Pan first explicit use、Mixer/Inspector row discovery、project-core automation/reload matrix、send failure rollback が既にあった。残件は app projection で base/automation/evaluation source を区別する evidence、app endpoint matrix での automation lane identity/reload pin、app endpoint undo 経路での send atomicity pin だった。この slice はその残件だけを実装した。

## matrix coverage

| cell | verdict | evidence |
| --- | --- | --- |
| Fader/Pan/Mute/Solo/SendLevel write/commit → projection/readback | Pass | `five_role_endpoint_matrix_survives_history_and_reload` |
| 同 Undo/Redo | Pass | 同上 |
| 同 Save/Reload | Pass | 同上 |
| 同 automation lane evaluation/reload | Pass | 同上。projection の `base`・`automation`・`reference_source=Automation`・評価値を確認 |
| Pan first explicit use/discover | Pass | `pan_mute_solo_endpoint_authority_observation` |
| driver-neutral Mixer/Inspector rows | Pass | `mixer_adapter_discovers_pan_and_send_level_targets`、`mixer_strip_targets_resolve_by_role_and_owner` |
| Send create failure atomicity | Pass | `send_create_failure_and_success_undo_stay_atomic_through_app_endpoint` |
| Send create success 1 Undo | Pass | 同上 |

## canonical verification

`mise run` を canonical lane とする。

| command | exit | verdict |
| --- | ---: | --- |
| `mise run fmt-check` | 1 | InfrastructureFailure (`cargo fmt` 起動時 os error 206。scoped rustfmt は Pass) |
| `mise run check synvelis-app` | 0 | Pass |
| `mise run lint synvelis-app` | 101→0 | Pass（初回は本 slice 指摘、修正後 rerun exit 0） |
| `mise run test synvelis-app --test pc_c4_04_app_composition --test pc_c4_06_control_op_surface --test pc_c4_observe_engine_wiring --test pc_c4_l1_typed_rejects --test view_mount` | 0 | Pass |
| `mise run test synvelis-app` | 0 | Pass |
| `mise run check synvelis-project` | 0 | Pass |
| `mise run test synvelis-project --test ctl_02` | 0 | Pass |
| `mise run check synvelis-player` | 0 | Pass |
| `mise run test synvelis-player --test ctl_02` | 0 | Pass |
| `mise run test-rt` | 0 | Pass |
| `mise run check-app-native` | 0 | Pass |
| `mise run lint-app-native` | 0 | Pass |
| `mise run check-headless-deps` | 0 | Pass |

補助証拠（canonical = mise）: scoped `rustfmt --edition 2024 --check` exit 0、`cargo test -p synvelis-app --test pc_c4_06_control_op_surface five_role_endpoint_matrix_survives_history_and_reload` exit 0、`send_create_failure_and_success_undo_stay_atomic_through_app_endpoint` exit 0。

branch CI: push 直後の `gh pr checks 854` は `no checks reported`。manual dispatch は完了ゲートにせず、main 検証は Daily CI に委譲する。

## pstack Verification

- Runtime Verification: Pass（実行した headless canonical scope）。endpoint matrix、send atomicity、package-wide app/project/player tests、`test-rt`、native static lanes、headless dependency boundary が exit 0。`fmt-check` は Windows `os error 206` の InfrastructureFailure であり Pass に計上しない。
- Formal Verification: NotRun。本 slice は Kani/TLA+/model checking/proof artifact や新規 formal proof target を追加していない。canonical tests は executable oracle であり formal proof とは主張しない。
- pstack session subagent review: NotRun。Dispatch が helper worker/sub-dispatch を認めず、単一 worker で実装・検証したため。未実行を実行済みにはしない。

## 非対象 gate

実 GUI-L2、EXT-L3、実 plugin ABI/OS、AudioLens、2Window、Realtime/Offline、DSP 音声出力の最終受入は NotRun/Deferred。headless Pass をそれらの Pass に転用しない。docs index は Coordinator が統合時に整備する。
