# Wave 2 未接続 lane の分類と手動入口

この文書は、CI-PHASE2 の Wave 2 対象だった未接続 mise task と `#[ignore]` test を、現行コードに照らして分類したものである。基準 revision は `bc93553d79d5265466e0c6b771448858e70433bf`（2026-12-22 時点の `origin/main` と同じ）である。

分類は「設計上どこに置くべきか」を示すのであって、現行 revision で実行済みであることや Pass を意味しない。CI 接続対象でも、未実行のまま緑として扱わない。workflow、製品コード、mise task はこの文書では変更しない。

## 判定基準

- **CI接続**: headless に自動化でき、入力・出力・OS が既存 CI と同じか、CI で再現できる。実 ABI artifact が必要でも、locked build から機械的に供給できるものはここに入れる。
- **手動明記**: 実機、実 OS endpoint、実 window、interactive session、OS 永続状態、大容量データ、人手の provisioning を必要とする。観測専用で acceptance test ではない診断 lane もここに入れる。
- **退役**: 保護対象がなくなった、完了した PoC である、または入力・出力・環境が完全に同じ lane が既にある。現行形が完全重複の task もここに入れる。

## 件数

| 対象 | CI接続 | 手動明記 | 退役・現行形の廃止 | 計 |
| --- | ---: | ---: | ---: | ---: |
| Wave 2 未接続 mise task | 30 | 16 | 1 | 47 |
| `#[ignore]` test（直接 109 + macro 展開 12） | 95 | 26 | 0 | 121 |

test 関数の退役候補はなかった。退役対象は test ではなく、完全重複した `test-tim03-production-transport` task の現行形である。

## 現行コードで修正した Phase 2 の読み違い

1. `controlled_vst3_metadata_is_unpublished` と `controlled_clap_metadata_is_unpublished` は、手動経路不明ではない。`scanner/tests.rs` の `controlled_real_abi` module 内にあるため、`cargo test --lib controlled_real_abi` の filter に一致する。`test-plugin-catalog-real-abi` は lib 側 4 件を期待し、その内訳は `scanner/jobs` の 2 件とこの metadata 2 件である。
2. `tim04_offline_export_l1/tail_gate.rs` は `test-tim04-offline-export-l1` では実行されない。`tools/run-tim04.mjs` が offline lane に `--skip tail_gate::` を渡している。したがって現行の canonical 実行経路はない。
3. `test-tim03-production-transport` と `test-tim03-dynamic-musical-transport` は、build から test filter まで完全に同じ command である。dynamic 側は baseline と dynamic evidence を両方出す設計なので、production 側は現行形では重複である。
4. `vstpreset_io.rs` は RF revision `d1604faa…` を要求し、現行 `Cargo.lock` の ruviform revision は `a06af087…` なので revision assert で止まる。`tim04_offline_export_l1/tail_gate.rs` でも CLAP row は同じ旧 revision を要求する。VST3 row にはその assert はないが、canonical lane から skip されているため実行経路は手動 provisioning だけである。保護対象の state/preset/tail 境界は現役なので、退役ではなく current lock への再基準化と CI 接続が必要である。

## Wave 2 mise task の分類

### CI接続

| task | 根拠 | 手動入口 |
| --- | --- | --- |
| `check-headless-deps` | headless package tree から GUI/native 依存の混入を検査する一意の静的 guard で、`check-full` では代替できない。 | `mise run check-headless-deps` |
| `lint-app-uitest` | `uitest` feature を有効にした Clippy は default lane の対象外である。 | `mise run lint-app-uitest` |
| `test-app-uitest` | `rvf.uitest.v1` seam を feature 有効で compile し、app test を fixture 環境付きで実行する。interactive window は要らない。 | `mise run test-app-uitest` |
| `test-app-product-headless` | GPUI-simulated event による product action test で、実 window ではない。 | `mise run test-app-product-headless` |
| `test-app-product-offscreen` | true offscreen framebuffer の pixel/frame 証拠を取る。実 OS window や人手確認ではなく、Linux Vulkan または macOS Metal で自動化できる。 | `mise run test-app-product-offscreen` |
| `test-fmt-batched` | batch formatter の unit edge case を検査する。`fmt-check` は production script の適用だけで、この contract は実行しない。 | `mise run test-fmt-batched` |
| `test-test-tmp-parser` | `test-tmp.bash` の引数解析と環境変数契約を検査する。`verify-full` でも呼ばれるが、`verify-full` 自体は CI にない。 | `mise run test-test-tmp-parser` |
| `test-formal-recovery-model` | recovery/ordering explicit-state model checker で、cargo test ではなく `tools/check-recovery-ordering-model.mjs` が bounded crash/interleaving exploration と negative controls を実行する。`test-full` では代替できない。 | `mise run test-formal-recovery-model` |
| `test-pc-c4-binding-negative-control` | PC-C4 harness が production composition seam だけを使うことを検査する deterministic negative control である。 | `mise run test-pc-c4-binding-negative-control` |
| `test-pc-c4-l1` | PC-C4 real ABI binding、typed reject、RT contract を headless L1 artifact で検査する。 | `mise run test-pc-c4-l1` |
| `test-pc-c4-l1-transport` | transport mutation 後の binding consistency を VST3/CLAP real ABI で検査する。 | `mise run test-pc-c4-l1-transport` |
| `test-pd-native-dock-gate` | Native Dock 未実装を pass に見せない blocker oracle で、artifact identity と unsupported row を fail-closed に照合する。Native Dock の pass evidence ではない。VST3 UID は現行 script が Windows byte-order 形を期待するため、最初の CI 接続は Windows、または OS 別 ID 補正後の Linux である。 | `mise run test-pd-native-dock-gate` |
| `test-pd-native-dock-gate-negative` | 上記 gate の wrong-source/missing-identity 検出を deterministic に検査する。 | `mise run test-pd-native-dock-gate-negative` |
| `test-plugin-catalog-real-abi` | controlled real ABI scanner、production catalog、metadata non-publish を count guard 付きで検査する。 | `mise run test-plugin-catalog-real-abi` |
| `test-tim03-automation-frame-matrix` | production automation/frame-offset matrix を real ABI で検査する。 | `mise run test-tim03-automation-frame-matrix` |
| `test-tim03-capability-matrix` | real ABI certification capability matrix で、測定 mismatch は panic する oracle である。 | `mise run test-tim03-capability-matrix` |
| `test-tim03-dynamic-musical-transport` | production composition 経由の baseline/dynamic musical transport evidence を両 format で検査する。 | `mise run test-tim03-dynamic-musical-transport` |
| `test-tim03-fault-isolation` | dedicated fault isolation を direct 6 件と macro 展開 12 件で検査する。 | `mise run test-tim03-fault-isolation` |
| `test-tim03-frame-boundary-matrix` | frame/boundary matrix に加えて、非 ignored の process boundary test 群も実行する。 | `mise run test-tim03-frame-boundary-matrix` |
| `test-tim03-instrument-transport` | direct L1 endpoint における plugin-side musical click law を independent PCM oracle で検査する。production end-to-end lane と入力経路が違う。 | `mise run test-tim03-instrument-transport` |
| `test-tim03-l1` | production wiring と limited process oracle の基礎 lane である。 | `mise run test-tim03-l1` |
| `test-tim03-loop-automation-coexistence` | 1 つの production transport/control clock における loop/transport と automation の coexistence を検査する。 | `mise run test-tim03-loop-automation-coexistence` |
| `test-tim03-s1-clap` / `test-tim03-s1-vst3` | arbitrary interior scheduling evidence を format ごとに検査する。 | `mise run test-tim03-s1-clap` / `mise run test-tim03-s1-vst3` |
| `test-tim03-stateful-boundary` | stateful process window と composition-owned lifecycle を real ABI で検査する。 | `mise run test-tim03-stateful-boundary` |
| `test-tim03-transport` | tempo/loop/seek/automation の host-side transport application を production composition seam で検査する。 | `mise run test-tim03-transport` |
| `test-tim04-l1` | TIM-04 L1 state/fault/offline attestation を headless artifact lane で検査する。 | `mise run test-tim04-l1` |
| `test-tim04-real-abi` | state snapshot、capability、fault、corrupt blob を real ABI で検査する。 | `mise run test-tim04-real-abi` |
| `test-tim04-offline-export-l1` | full offline export と independent PCM oracle を検査する。ただし `tail_gate::` はこの lane では実行されない。 | `mise run test-tim04-offline-export-l1` |
| `test-vcs-write-timeout` | 本番 60 秒 push deadline と二重 push 防止を検査する。長いが deterministic で、ネットワークも実機も使わない。 | `mise run test-vcs-write-timeout` |

### 手動明記

| task | 根拠 | 手動入口 |
| --- | --- | --- |
| `check` / `lint` / `test` | package 指定の Stage 0 入口。workspace 相当の完了証拠は `check-full` / `lint-full` / `test-full` が持つ。 | `mise run check <package>` など |
| `check-cli` / `lint-cli` / `test-cli` | `synvelis-cli` は workspace full lane に含まれる。個別 lane は局所確認用である。 | `mise run check-cli` など |
| `check-app-uitest` | 軽い compile 入口。CI 側の一意な欠損は `lint-app-uitest` と `test-app-uitest` で埋める。 | `mise run check-app-uitest` |
| `check-msrv-toolchain` | `test-msrv` の先頭で MSRV toolchain 下に indirect 実行される。単独 CI は不要。 | `mise run check-msrv-toolchain` |
| `check-ruviform-rev` | lock/vendor/manifest pin は shared `ruviform-dep-access` action が CI で検査する。rev 更新後の local 確認用である。 | `mise run check-ruviform-rev` |
| `test-ci-tracker-entry` | `ci-issue-tracker-reconcile.test.mjs` は `test-ci-inputs` に含まれ、そちらが CI 接続済みである。 | `mise run test-ci-tracker-entry` |
| `test-tracked-inputs` | `tracked-inputs` と `document-locations` は `test-ci-inputs` に含まれ、そちらが CI 接続済みである。 | `mise run test-tracked-inputs` |
| `test-formal` | `synvelis-gateway` / `synvelis-recording` の formal journal suite には `#[ignore]` がなく、`test-full` の workspace test に含まれる。focused local lane として残す。 | `mise run test-formal` |
| `test-vcs-write` | deadline test 以外は非 ignored で `test-full` に含まれる。deadline test は `test-vcs-write-timeout` を CI 接続対象にする。 | `mise run test-vcs-write` |
| `test-tim03-frame-indexed-shape-probe-clap` / `test-tim03-frame-indexed-shape-probe-vst3` | 計測 row の shape を出す診断 lane で、exactness を verdict にしない。acceptance gate ではない。 | `mise run test-tim03-frame-indexed-shape-probe-clap` / `mise run test-tim03-frame-indexed-shape-probe-vst3` |
| `verify-full` | 現在 OS の標準検証を束ねる local aggregate。CI は各 full lane を個別に evidence へ記録する。 | `mise run verify-full` |

### 退役・現行形の廃止

| task | 判定 | 扱い |
| --- | --- | --- |
| `test-tim03-production-transport` | `test-tim03-dynamic-musical-transport` と command が完全一致し、dynamic 側は baseline と dynamic evidence を両方出す。入力・出力・環境の差がない。 | 現行形は退役候補。別 PR で task を削除するか、baseline test だけを選ぶ明示 filter に変える。test 関数自体は dynamic lane から CI 接続する。 |

## `#[ignore]` test の分類

### CI接続: 95 件

#### Plugin Catalog real ABI — 8 件

対象は `real_isolated_batch_rejects_changed_module_then_commits_explicit_retry`、`real_isolated_duplicate_class_rejects_both_artifacts_and_allows_fresh_retry`、`controlled_vst3_metadata_is_unpublished`、`controlled_clap_metadata_is_unpublished`、`controlled_real_abi_production_scan_confirm_commits_verified_catalog`、`controlled_real_abi_production_queued_confirmation_cancel_before_drain_does_not_publish`、`controlled_real_abi_production_queued_scan_cancel_before_drain_does_not_capture`、`controlled_real_abi_production_replaced_generation_wins_over_late_prior_scan` である。

`test-plugin-catalog-real-abi` が lib 4 件と production integration 4 件を別々に count guard する。metadata 2 件は module 名経由で lib filter に入る。手動入口は `mise run test-plugin-catalog-real-abi`。

#### PC-C4 — 11 件

- `test-pc-c4-l1`: `pc_c4_l1_vst3_real_abi_binding`、`pc_c4_l1_clap_real_abi_binding`、`rt_pc_c4_l1_vst3_allocation_free_nonblocking_contract`、`rt_pc_c4_l1_clap_allocation_free_nonblocking_contract`
- `test-pc-c4-l1-transport`: `pc_c4_l1_clap_reconnect_async_output_report_gate`、`pc_c4_l1_vst3_reconnect_binding`、`pc_c4_l1_clap_reconnect_binding`、`pc_c4_l1_vst3_transport_binding`、`pc_c4_l1_clap_transport_binding`
- typed reject は `test-pc-c4-l1` が実行する `pc_c4_l1_vst3_typed_rejects`、`pc_c4_l1_clap_typed_rejects`

いずれも production composition seam と real ABI fixture を使う headless oracle であり、手動入口は対応する mise task である。

#### Product offscreen — 3 件

`two_product_windows_draw_for_each_theme_density_and_viewport`、`live_transport_motion_changes_the_visible_deck_without_remount`、`user_theme_commands_apply_to_both_fixed_mounts_and_persist_without_touching_transport` は、true offscreen framebuffer の product view 証拠である。実 OS window ではないため CI に接続できる。手動入口は `mise run test-app-product-offscreen`。

#### TIM-03 acceptance oracle — 46 件

- arbitrary interior scheduling: `vst3_arbitrary_interior_scheduling`、`clap_arbitrary_interior_scheduling`
- automation/frame matrix: `vst3_automation_frame_matrix`、`clap_automation_frame_matrix`
- capability certification: `clap_certification`、`vst3_certification`
- fault isolation direct: `vst3_none_dedicated_isolation`、`vst3_abort_dedicated_isolation`、`vst3_hang_dedicated_isolation`、`clap_none_dedicated_isolation`、`clap_abort_dedicated_isolation`、`clap_hang_dedicated_isolation`
- fault isolation macro 展開: `vst3_exit_dedicated_isolation`、`vst3_error_dedicated_isolation`、`vst3_rt_alloc_dedicated_isolation`、`vst3_bad_time_dedicated_isolation`、`vst3_invalid_dedicated_isolation`、`vst3_permission_denied_dedicated_isolation`、`clap_exit_dedicated_isolation`、`clap_error_dedicated_isolation`、`clap_rt_alloc_dedicated_isolation`、`clap_bad_time_dedicated_isolation`、`clap_invalid_dedicated_isolation`、`clap_permission_denied_dedicated_isolation`
- frame/boundary matrix: `vst3_frame_boundary_matrix`、`clap_frame_boundary_matrix`
- instrument transport: `clap_instrument_transport_clicks`、`vst3_instrument_transport_clicks`
- loop/automation coexistence: `vst3_loop_automation_coexistence`、`clap_loop_automation_coexistence`
- process oracle: `tim03_l1_vst3_production_wiring_and_limited_process_oracle`、`tim03_l1_clap_production_wiring_and_limited_process_oracle`
- production musical transport: `vst3_production_musical_transport`、`clap_production_musical_transport`、`vst3_production_tempo_undo_redo`、`clap_production_tempo_undo_redo`
- scheduled negative/plan install: `vst3_scheduled_negative`、`clap_scheduled_negative`、`vst3_scheduled_plan_install`、`clap_scheduled_plan_install`
- stateful boundary: `vst3_stateful_boundary`、`clap_stateful_boundary`
- transport application: `tim03_l1_vst3_transport_application`、`tim03_l1_clap_transport_application`、`tim03_l1_vst3_transport_application_above_unity`、`tim03_l1_clap_transport_application_above_unity`

これらは fake plugin を使わない production composition/public seam または明示的な direct endpoint oracle である。shape probe だけを除き、unsupported/notrun row を pass と記録しない verdict 設計になっている。scheduled negative/plan install だけ canonical mise task がないため、別 PR で wrapper task を追加してから CI に接続する。現在の補助入口は次のとおりである。

```sh
node tools/run-l1-fixture-test.mjs -p synvelis-app --test tim03_l1_scheduled_negative -- --ignored --test-threads=1 --nocapture
node tools/run-l1-fixture-test.mjs -p synvelis-app --test tim03_l1_scheduled_plan_install -- --ignored --test-threads=1 --nocapture
```

#### TIM-04 canonical lane — 15 件

- `test-tim04-l1`: `l1_stateful_offline_attestation`、`l1_scan_lifecycle_and_capture_quality_matrix`、`l1_stateful_save_mutate_restore_save_roundtrip`、`l1_fault_projection_and_old_blob_protection`、`l1_permission_fault_matrix_real_rfst`
- `test-tim04-real-abi`: `artifact_resolution_and_scan_surface_fail_closed`、`capability_matrix_is_measured_for_real_test_plugins`、`vst3_distributed_stateful_roundtrip_oracle`、`vst3_single_stateful_roundtrip_oracle`、`clap_stateful_roundtrip_oracle`、`vst3_fault_permission_state_contract`、`clap_fault_permission_state_contract`、`corrupt_and_missing_blobs_restore_as_typed_failures`
- `test-tim04-offline-export-l1`: `vst3_stateful_full_export_matches_independent_pcm_oracle`、`clap_stateful_full_export_matches_independent_pcm_oracle`

いずれも locked artifact build から供給できる headless real ABI lane である。手動入口は対応する mise task である。

#### current lock artifact provisioning が必要な state/tail/preset — 11 件

- `plugin_tail_l1.rs`: `stateful_vst3_revalidates_zero_only_for_the_same_live_unchanged_binding`、`equal_numeric_bindings_in_different_hosts_do_not_share_evidence`
- `vstpreset_io.rs`: `real_single_component_preset_restores_live_state_and_pcm`、`real_distributed_preset_restores_live_state_and_pcm`
- `tim04_offline_export_l1/tail_gate.rs`: `live_tail_gate_publishes_same_state_and_bit_exact_pcm`、`live_tail_gate_keeps_last_good_on_real_state_mutation`、`live_tail_gate_refuses_another_connection_generation_before_staging`、`live_tail_gate_does_not_publish_without_independent_offline_attestation`、`live_tail_gate_refuses_real_clap_state_without_a_tail_extension`、`live_tail_gate_publishes_stateful_clap_zero_tail_and_bit_exact_pcm`、`live_tail_gate_keeps_last_good_when_stateful_clap_gain_changes`

対象の `L1PluginTailProof`、offline master export の live tail gate、Player state port は現役である。したがって退役ではない。一方で、vstpreset と tail gate の一部は旧 RF revision を hard-code し、tail gate は canonical lane から明示的に skip されている。これらの test は Linux 専用なので、最初の CI 接続は Linux verify に限定される。Windows の plugin host 受入に使うには、fixture 名・artifact layout・byte order を OS ごとに分ける generalization が別途必要である。CI 接続前に、revision を `Cargo.lock` の current lock から導く harness、tail fixture build、canonical mise task を別 PR で作る必要がある。

現在の補助入口は、artifact を外部で provisioned した場合に限り次の direct command である。これらは canonical entry ができるまでの診断用で、完了証拠にはしない。

```sh
# Linux, plugin_tail_l1: SV1048_VST3_RUNNER/_SHA256 と SV1048_VST3_ARTIFACT/_SHA256 が必要
cargo test --locked -p synvelis-render --test plugin_tail_l1 -- --ignored --test-threads=1

# Linux, vstpreset: SV1065_RF_FIXTURE_REVISION / SV1065_VST3_MODULE / SV1065_VST3_MODULE_SHA256 が必要
# ただし現行 test は d1604faa… を要求するため、current lock では revision assert に失敗する
cargo test --locked -p synvelis-player --test vstpreset_io -- --ignored --test-threads=1

# Linux, tail_gate: SV1048_{VST3,CLAP}_{RUNNER,ARTIFACT} と各 SHA、CLAP zero-tail では
# SV1048_CLAP_TAIL_ARTIFACT/_SHA256 / SV1048_CLAP_TAIL_FIXTURE_REVISION が必要
# ただし現行 test は CLAP runner の RF revision d1604faa… を要求する
cargo test --locked -p synvelis-render --test tim04_offline_export_l1 tail_gate:: -- --ignored --test-threads=1
```

#### VCS deadline — 1 件

`vcsw_fault_02_deadline_rechecks_without_double_push` は実 Git 操作と 60 秒 deadline を使うが、外部 service や人手操作は不要である。手動入口は `mise run test-vcs-write-timeout`。

### 手動明記: 26 件

| 群 | test | 手動入口と理由 |
| --- | --- | --- |
| TIM-03 shape probe（2） | `vst3_frame_indexed_shape_probe`、`clap_frame_indexed_shape_probe` | `mise run test-tim03-frame-indexed-shape-probe-vst3` / `-clap`。row 収集と schema guard はあるが exactness verdict を持たない診断 lane で、acceptance CI には置かない。 |
| Windows Credential Manager（1） | `windows_credential_manager_roundtrip_opt_in` | Windows で `cargo test --locked -p synvelis-app --test credential_resolver windows_credential_manager_roundtrip_opt_in -- --ignored --exact`。実 OS credential store に一意 entry を書き、削除する。CI の共有 runner には置かない。 |
| TIM-02 OS endpoint（1） | `os_endpoint_live_input_reaches_real_abi_instrument` | `mise run test-tim02-os-endpoint`。provisioned virtual endpoint がない環境では `not_run` を期待する手動 EXT-L3 lane。 |
| real FS crash/recovery（5） | `sv84_real_01_kill_mid_publish_reopen_invariant`、`sv84_real_02_save_cas_retry_recovers_after_process_kill`、`sv84_real_03_failed_publish_and_conflict_never_advance_head`、`realfs_probe_fs_capabilities`、`realfs_unsynced_tail_survives_process_kill` | `mise run test-project-real-fs` / `mise run test-recording-real-fs`。実 FS と process kill を使い、power-loss 相当の一部は非破壊的に再現できないため手動 lane のままにする。 |
| large WAV/import probe（3） | `meter_large_wav_copy_and_digest`、`large_wav_64`、`large_wav_256` | 64/256 MiB payload と memory/read-size probe。大容量 local scratch を明示して手動実行する。下記の direct command を使う。 |
| real audio input（10） | `real_input_device_records_through_input_adapter`、`real_input_probe_reports_timestamp_fields`、`real_two_track_capture_records_both_inputs`、`real_device_records_end_to_end_through_stream_writer`、`real_rt_queue_full_fails_stop_and_preserves_prefix`、`real_format_rate_reject_is_fail_closed`、`real_punch_boundaries_are_sample_exact`、`real_long_capture_monitors_frame_continuity`、`real_multi_device_same_clock_records`、`real_deterministic_pcm_source_records_not_run` | `mise run test-recording-real-input`。実 audio hardware または明示 provisioned device が必要で、device 不在は skip/not_run。 |
| virtual endpoint consumer（1） | `virtual_endpoint_records_through_production_recorder` | `mise run test-recording-virtual-endpoint`。`virtual-endpoint-consumer-acceptance` workflow の手動 dispatch に接続済みだが、endpoint provisioning 依存なので通常 CI には置かない。 |
| RF64 large allocation（2） | `rf64_allocated_broadcast_probe_64mib`、`rf64_allocated_long_broadcast` | Linux と canonical scratch、Python 3、64 MiB/4 GiB 超の書き込みbudget が必要。下記の direct command を使う。 |
| real-window fixture generator（1） | `write_clip_bundle` | `SV175_FIXTURE_BUNDLE=<bundle-dir> cargo test --locked -p synvelis-workspace --test fixture_bundle -- --ignored`。検証 oracle ではなく、real-window 検証用 fixture を作る手動 generator。 |

large WAV と RF64 の補助入口は次のとおりである。どちらも canonical mise task がまだないため、完了証拠ではなく診断用として扱う。

```sh
# large WAV unit probe
cargo test --locked -p synvelis-player --lib meter_large_wav_copy_and_digest -- --ignored

# large WAV integration probes
cargo test --locked -p synvelis-player --test stream_import large_wav_ -- --ignored --test-threads=1

# Linux RF64 probes; SYNVELIS_RF64_TEST_ROOT は既存の canonical directory
SYNVELIS_RF64_TEST_ROOT=<canonical-scratch> cargo test --locked -p synvelis-render --test broadcast_export allocated::rf64_allocated_broadcast_probe_64mib -- --ignored --exact --test-threads=1
SYNVELIS_RF64_TEST_ROOT=<canonical-scratch> cargo test --locked -p synvelis-render --test broadcast_export allocated::rf64_allocated_long_broadcast -- --ignored --exact --test-threads=1
```

### 退役: 0 件

現行コードに保護対象が残らない test、完了した PoC、完全に重複する test は見つからなかった。重複しているのは test ではなく `test-tim03-production-transport` task の選択範囲である。

## 別 PR の具体案

### PR案 A: static/feature lane を既存 verify job へ追加する

対象は `check-headless-deps`、`test-fmt-batched`、`test-test-tmp-parser`、`test-formal-recovery-model`、`test-pd-native-dock-gate-negative`、`test-vcs-write-timeout`、`lint-app-uitest`、`test-app-uitest`、`test-app-product-headless`、`test-app-product-offscreen` である。

既存 `.github/workflows/ci.yml` の `verify` job に step として入れ、job 数は増やさない。offscreen lane は `any(target_os = "linux", target_os = "macos")` に限られているため、最初は Linux verify にだけ必須化し、Windows verify では実行しない。Linux では software Vulkan が必要なら dependency install step に最小 package を足し、offscreen lane が空 selection にならない count guard を付ける。macOS は required にせず、必要なら独立した `verify-macos` observed leg にだけ同じ lane を置く。

### PR案 B: real ABI oracle lane を既存 verify matrix へ段階的に追加する

対象は `test-plugin-catalog-real-abi`、`test-pc-c4-l1`、`test-pc-c4-l1-transport`、`test-pc-c4-binding-negative-control`、`test-pd-native-dock-gate`、TIM-03 の CI 接続対象 12 lane、`test-tim04-l1`、`test-tim04-real-abi`、`test-tim04-offline-export-l1` である。

cross-platform real ABI lane は接続前に Linux と Windows で実行し、失敗が残る lane は緑化済みのものから先に入れる。`test-pd-native-dock-gate` は現行 script が Windows byte-order の VST3 UID を期待するため、最初は Windows verify に入れるか、OS 別 UID 補正を同じ PR で行ってから Linux にも入れる。失敗を oracle 緩和で消さない。artifact build が重複するため、`run-l1-fixture-test.mjs` / `run-tim04.mjs` が出力する compiler-artifact provenance を流用し、format/case count が 0 にならない guard を workflow evidence に残す。60 分 timeout を超える場合は、lane を削るのではなく、実測に基づいて既存 job 内の OS 配分と timeout を調整する。

`test-tim03-production-transport` はこの PR で削除するか、baseline test だけを選ぶ filter へ変える。何も変えずに両方を CI へ入れると、同じ test を同じ環境で 2 回実行する。

### PR案 C: current lock artifact provisioning と manual wrapper を整える

`tim03_l1_scheduled_negative` / `tim03_l1_scheduled_plan_install` に canonical mise task を追加する。`plugin_tail_l1`、`vstpreset_io`、`tim04_offline_export_l1/tail_gate` については、hard-coded RF revision をやめ、`Cargo.lock` の current revision から artifact を構築して SHA receipt を生成する harness を作る。`tail_gate::` を skip している現行 offline lane と別に、tail gate 専用 lane を作ってから PR案 B の real ABI 群へ加える。

大容量 WAV/RF64、Credential Manager、real-window fixture generator には、それぞれ `manual` と分かる mise wrapper を追加してよい。ただし wrapper を作っても CI には接続しない。direct command は canonical wrapper ができるまでの診断入口であり、完了証拠には使わない。

## 既に手動 lane として扱うもの

`test-recording-real-input`、`test-recording-real-fs`、`test-project-real-fs`、`test-recording-virtual-endpoint`、`test-tim02-os-endpoint`、`test-formal-kani`、`test-app-uitest-ctl`、`run-app-native` は、実機・実 FS・endpoint provisioning・対話 session を必要とする。これらを CI 接続候補として数えない。endpoint consumer acceptance だけ既存の manual workflow dispatch を使い、それ以外は上記の mise entry から実行する。
