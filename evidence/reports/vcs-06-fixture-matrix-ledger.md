# VCS-06 Fixture-Level Fault Matrix — Evidence Ledger (synvelis#97)

Integrated acceptance evidence for VCS-01..VCS-05. Every row records an
independently observed Expected/Observed pair. `Pass` here means *the
stated headless/fixture lane only* — it never implies real GUI, OS
durability, provider/remote, plugin-host, RT, or consumer acceptance.
Those lanes are `NotRun`/`Unsupported` with reasons, per the vocabulary
in `docs/specs/sf-06-cross-gate-oracle-case-ledger.md`.

## Environment (all rows unless noted)

| Field | Value |
| --- | --- |
| Synvelis commit | `fac3472f` (origin/main at branch point) + this change set — VCS-APPLY-11 capability implementation measured on the render_policy Safe Apply slice (Refs synvelis#808); `d3d23477` (origin/main at branch point) + merge `e7096a10` + compare-slice change set — VCS-DIFF-12 typed-change flip + prior VCS-APPLY-11 boundary observation (Refs synvelis#97); `74a835823db8f8eb88d69252609124474dd0b5f6` (origin/main) + matrix slice change set — VCS-DIFF-12/VCS-RESTORE-11/VCS-APPLY-11 originally measured on the render_policy matrix slice (Refs synvelis#97); earlier base `34387c4e31afb90d7e0d5266d4e87d81d4e8b329` — VCS-DIFF-11 re-measured on the variant diff adapter slice (synvelis#457); VCS-RESTORE-10 re-measured on the variant provenance restore slice (synvelis#458); earlier rows measured under `3da82c5`/`1093530`/`7822857`/`7925660`/`099e7ea`. VCS-GIT-REAL-local / RESTORE/ APPLY-WIN-FS rows measured on `test/97-vcs06-real-git-fs-fault` (base `7c206289`) |
| Cargo.lock Ruviform SHA | `c6d87d19167aa56f23d9eaa46f02e85f2faf1fa7` (VCS-DIFF-12/RESTORE-11/APPLY-11 rows); `fd1d4d5f4de57092b96ad1cd309b85fe47cbef38` (VCS-DIFF-11/RESTORE-10 rows; earlier rows measured under `9865cd57`/`b02942c2`/`0f5b5737`) |
| OS | Windows (win32), NTFS |
| Toolchain | rustc 1.99.1 (58cf8f9c3; VCS-DIFF-11/RESTORE-10 rows — earlier rows under rustc 1.99.0), git 2.54.0.windows.1 |
| Schema | `SCHEMA_VERSION = 16` (render_policy persisted since v15 — synvelis#518; variant_sets since v14; monitoring since v12, plugin_instances since v13); `DIFF_POLICY_VERSION = 5` for VCS-DIFF-12/APPLY-11 re-measured rows (policy v4 for original matrix rows); v5 projection fixture |
| Fixture | temp-dir `ProjectController` + `ImmutableSnapshot`; real temp git repos via `git` CLI; `DirectoryApplyJournal`/`DirectoryPluginStateStore` on real FS |
| CI/PR | see PR body (Refs synvelis#97) |

Status vocabulary: `Pass` = measured pass in the stated lane;
`Pass*` = persisted/headless-layer pass only; `Fail` = measured failure;
`NotRun` = lane exists but was not measured here; `Unsupported` =
capability genuinely unavailable; `Blocked` = implementation missing.

## VCS-SNAP-01..06 — immutable snapshot resolver

Fixture: `crates/synvelis-project/tests/vcs01_snapshot.rs` (+
`vcs06_*` cross-checks). Lane: headless capture/resolve only.

| Case | Expected | Observed | Status | Recovery/Rollback |
| --- | --- | --- | --- | --- |
| VCS-SNAP-01 Captured Live | live capture pins revision+digest, immutable across edits/undo/save | `live_capture_is_immutable_across_edits_undo_and_save` Pass | Pass* | n/a (read-only) |
| VCS-SNAP-02 Saved HEAD | saved resolve pins HEAD; mid-window HEAD movement → HeadConflict | `saved_head_movement_inside_window_is_head_conflict`, `saved_head_ref_pin_*`, `saved_resolve_without_head_is_not_found` Pass | Pass* | conflict is explicit error, no retry |
| VCS-SNAP-03 Recovery | recovery checkpoint isolated from saved HEAD | `recovery_checkpoint_is_isolated_from_saved_head` Pass | Pass* | n/a |
| VCS-SNAP-04 VCS fixed revision | staged/committed locators resolve via port; generation/index drift → IndexChanged; partial stage explicit | `vcs_staged_*`, `vcs_committed_*`, `wrong_locator_variant_is_invalid_locator` Pass | Pass* | stale generation rejected, never silent |
| VCS-SNAP-05 old-v5 projection | v5 envelope projects read-only into current schema | `v5_snapshot_projects_read_only_into_current_schema` Pass | Pass* | projection only, no source rewrite |
| VCS-SNAP-06 unknown/corrupt/missing | unknown schema rejected; corrupt → explicit failure; missing/unknown assets → Degraded not silent | `unknown_and_too_old_schema_versions_are_rejected`, `corrupted_and_invalid_snapshots_are_explicit_failures`, `missing_unknown_and_unresolved_regions_are_degraded`, `absent_probe_marks_every_asset_unknown_not_present` Pass | Pass* | degraded completeness recorded |
| VCS-SNAP read-only oracle | resolution never mutates controller/store/VCS port | `resolution_never_mutates_controller_store_or_vcs_port`, `stale_live_revision_is_explicit`, `cancelled_token_fails_explicitly_at_phase_boundaries`, `oversized_snapshot_is_budget_exceeded` Pass | Pass* | — |
| VCS-SNAP-REAL-* (live GUI session, RT thread, real provider E2E) | — | not measured | **NotRun** | needs #114 real GUI + device/RT lanes |

## VCS-DIFF-01..12 — semantic diff / ChangeSet

Fixture: `vcs02_diff.rs` + `vcs02_render_policy_diff.rs` +
`vcs06_diff_matrix.rs` +
`vcs06_monitoring_matrix.rs` + `vcs06_variant_matrix.rs` +
`vcs06_render_policy_matrix.rs`. Lane:
headless compare only.

| Case | Expected | Observed | Status | Recovery/Rollback |
| --- | --- | --- | --- | --- |
| VCS-DIFF-01 Track/Lane/Clip | add/remove/modify/move classified semantically | `track_name_change_is_modified`, `ab_ba_reverses_directional_kinds`, `aa_is_equal_and_comparison_is_deterministic` Pass | Pass | deterministic AB/BA |
| VCS-DIFF-02 Note propagation | clip-local note edit/add → typed Note changes | `clip_note_edit_and_addition_are_typed_changes` (vcs06) Pass | Pass | — |
| VCS-DIFF-03 lane ordering | same-set reorder → `Reordered`, no entity churn | `lane_order_change_is_reordered_not_modified` (vcs06) Pass | Pass | — |
| VCS-DIFF-04 FX/routing | processor reorder → `Reordered`; connection rewire/add/remove typed | `processor_reorder_is_reordered`, `existing_connection_rewire_is_reconnected`, `connection_add_remove_is_added_removed` Pass | Pass | — |
| VCS-DIFF-05 Automation | region point edit → `Modified`; interpolation shape change detected | `automation_region_edit_is_modified`, `automation_interpolation_change_is_modified` (vcs06) Pass | Pass | — |
| VCS-DIFF-06 Asset | content swap → `Replaced`; addition → `Added` | `asset_content_swap_is_replaced`, `asset_added_is_typed_add_not_reorder` (vcs06) Pass | Pass | — |
| VCS-DIFF-07 MIDI note payload | velocity edit → `Modified`, add → `Added` | `midi_note_edit_and_addition_are_typed_changes` (vcs06) Pass | Pass | — |
| VCS-DIFF-08 Unknown/Ambiguous | missing/unknown asset, opaque state, cross-kind collision, owner conflict, cross-project → `Unknown`/`Ambiguous`, never `Equal` | `missing_asset_blocks_equal_promotion`, `unknown_asset_status_is_unresolved_source`, `unknown_opaque_state_blocks_equal`, `cross_kind_raw_collision_is_ambiguous_identity`, `owner_reference_conflict_is_ambiguous_identity`, `different_project_ids_are_unknown_not_diffed` Pass | Pass | `Partial` completeness propagates |
| VCS-DIFF determinism/cache/budget | AA equal; cache identity; budget/cancel explicit | `change_set_cache_returns_identical_result`, `budget_exceeded_and_cancel_are_explicit_errors`, `pre_v6_snapshot_marks_routing_partial_projection` Pass | Pass | — |
| VCS-DIFF-09 TrackMonitorDecl | decl upsert → `Added` keyed on `TrackId`; field edit → `Modified` + field evidence; clear → `Removed`; no `Track` duplicate; `Recording` domain; AA = `Equal`; Recording 除外で monitor-only 差分 `Equal` / Recording のみで `Different`; 異 `project_id` → `Unknown` + `AmbiguousIdentity{CrossProject}` | `track_monitor_decl_add_modify_clear_are_typed_changes` (vcs06, `a218944b` policy v2 / schema v13) Pass | Pass | — |
| VCS-DIFF-10 PunchMarks | `{None,None}`→declared → `Added` + `SemanticTimeRange::Musical [in,out)`; mark edit → `Modified` + `punch_in` evidence; declared→`{None,None}` → `Removed` + covered span; partial `{in,None}` → `Added` + range 無し; inverted `{out<in}` → `Modified` + range 無し; `Recording` domain | `punch_marks_presence_transitions_are_typed_changes` (vcs06, policy v2 / schema v13) Pass | Pass | — |
| VCS-DIFF-11 variant_sets | variant-set insertion/mutation のみ差分 → typed change として観測されるべき（`Unknown` を `Equal` にしない方針と整合） | `variant_set_presence_and_mutation_are_typed_changes`・`mixed_diff_reports_track_and_variant_changes` (vcs06, schema v14, policy v4) — fork/adopt のみ差分で `overall=Different`・`VariantSet` `Added` + `VariantBranch` `Added`×2 の typed change、mixed diff（variant set + track rename）で Track `Modified` + variant typed change の双方を emit。vcs07 で presence/field/adopt-swap/content-swap/domain-exclusion/cross-kind-collision/apply-fail-closed を pin | **Pass** | `ObjectKind::VariantSet`/`VariantBranch` + `ComparisonDomain::Variants` + `VariantsAdapter` + `raw_kind_map` 登録を実装（synvelis#457・`docs/designs/variant-sets-vcs-diff.md`）。apply surface は `Unsupported` fail-closed のまま（VCS-APPLY-10 Blocked 維持） |
| VCS-DIFF-12 render_policy | render_policy のみ差分（digest 差あり）→ deterministic typed change として観測され `Equal`/`Complete` に落ちない（persisted 差分を `Equal` にしない方針と整合） | `render_policy_only_difference_is_typed_change`・`render_policy_aa_equal_is_fast_path` (vcs06, schema v16 / render_policy since v15, policy v5) + `render_policy_only_difference_is_deterministic_typed_change_ab_ba`・`render_policy_absence_null_and_congruence_are_distinguished`・`render_policy_nested_value_is_one_opaque_exact_leaf`・`pre_v15_absence_is_true_absence_not_migration_projection`・`render_policy_respects_project_domain_exclusion`・`render_policy_some_null_collapses_at_persistence_boundary` (vcs02_render_policy_diff, policy v5) — policy v5 `ProjectMetaAdapter` が render_policy を presence-aware opaque exact leaf（`"absent"` / `"present:{canonical}"`）として比較し、render-policy-only 差分が AB/BA 両方向・反復で deterministic な Project singleton `Modified`×1（`render_policy` 1 leaf・nested 内部 path 再帰なし・before/after `SemanticValueRef` digest 差あり）の `Different`/`Complete`・0 unresolved。encoding-level で `None`（absent）と `Some(Value::Null)` を区別（manual projection pin）。`1` vs `1.0`・nested scalar 差異も `Different`。pre-v15 absence は true absence（実 migration ladder・suppression なし）。Project domain exclusion で `Equal`。AA は同一 bytes fast path | **Pass** | compare coverage は policy v5 で実装済み（`docs/specs/render-policy-vcs-diff.md`・`docs/designs/render-policy-vcs-diff.md`）。正直な境界: real persistence pipeline では `Some(Value::Null)` が serde round-trip で `None` へ collapse するため end-to-end の null-present vs absent は projection-level `Equal` に収束する（storage 表現の性質・diff gap ではない — `render_policy_some_null_collapses_at_persistence_boundary` が pin、`project.rs` serde 契約は本 slice scope 外）。merge engine guard `render-policy-not-in-vcs02-projection` の整理・render-policy apply capability は引き続き未対応 |
| VCS-DIFF real plugin/consumer diff view | — | not measured | **NotRun** | consumer/precision lanes #219/#294 |

## VCS-GIT-01..06 — git read provider

Fixture: `vcs03_git_provider.rs` + `vcs06_git_matrix.rs`. Lane: real local
temp git repos, read-only oracle on index/HEAD/worktree.

| Case | Expected | Observed | Status | Recovery/Rollback |
| --- | --- | --- | --- | --- |
| VCS-GIT-01 fixed Commit/Tree/Parent | fixed revisions immune to branch/tag moves; merge keeps all parents | `linear_history_and_fixed_revision_survive_branch_move`, `branch_and_tag_moves_do_not_change_fixed_reads`, `merge_commit_preserves_all_parents`, `rename_and_delete_are_visible_across_fixed_revisions` Pass | Pass | — |
| VCS-GIT-02 Index/WorkTree/Commit separation | staged snapshot pins index generation; drift → IndexChanged; worktree status separate | `index_generation_tracks_staging_changes`, `staged_snapshot_reads_index_and_detects_partial_stage`, `staged_snapshot_and_working_status_report_index_state`, `merge_conflict_marks_staged_snapshot_incomplete` (vcs03) + vcs01 staged cases Pass | Pass | stale generation rejected |
| VCS-GIT-03 Partial stage / missing assets | partial stage explicit; untracked asset Missing never silent-equal; missing LFS degraded not pointer bytes | `untracked_asset_is_missing_never_silent_equal`, `missing_lfs_object_is_degraded_never_pointer_bytes`, `vcs_staged_partial_stage_is_explicit_failure`, `vcs_staged_absent_project_file_is_partial_stage` Pass | Pass | degraded recorded |
| VCS-GIT-04 identity | repository_id vs project path separation; SHA-1/SHA-256 object formats distinct from ContentDigest | `repository_identity_separates_repos_and_project_paths`, `detect_workspace_reports_identity_and_format`, `sha256_object_format_is_distinct_from_content_digest` Pass | Pass | — |
| VCS-GIT-05 symlinks/gitlinks/submodule | symlink mode preserved, link-target bytes never followed; gitlink reported not fetched | `gitlink_entries_are_reported_not_fetched` (vcs03), `symlink_index_entry_keeps_link_target_bytes` (vcs06, `update-index --cacheinfo 120000`) Pass | Pass | — |
| VCS-GIT-06 cancel/secret/budget | cancel aborts every op; no credential material in provider surface; history page clamped, limit=0 rejected | `cancelled_token_aborts_every_operation` (vcs03), `remote_credentials_never_surface_in_provider_output`, `history_limit_is_clamped_and_zero_rejected` (vcs06) Pass | Pass | — |
| VCS-GIT read-only oracle | provider never mutates checkout/index/worktree/HEAD or project session | `exercise_provider`/`repo_oracle` invariance checks (vcs03) Pass | Pass | oracle compares full repo state |
| VCS-GIT-REAL-01 packed object/ref read | `pack-refs --all` + `repack -ad` + `gc --prune=now` 後も fixed revision/HEAD/tag/branch 解決と staged index read が不変 | `gc_pack_refs_and_repack_keep_fixed_revision_reads` (vcs06, `packed-refs` 存在 + loose `refs/heads/main` 消失を assert) Pass — Win32 local git 2.54.0 | Pass | packed-refs/packfile read path only; remote/auth lanes not implied |
| VCS-GIT-REAL-02 pruned revision → typed error | ref 削除 + reflog expire + `gc --prune=now` で真に object を除去した revision は `RevisionGone`（silent success ではない） | `pruned_commit_is_revision_gone_not_silent` (vcs06; `cat-file -e` で不存在を確認後 `VcsError::RevisionGone`) Pass | Pass | sv#335 post-fix semantics (`Ok(None)`/`RevisionGone`) |
| VCS-GIT-REAL-03 file:// remote force-push + fetch | `file://` bare remote への push、第二 clone からの divergent force-push、fetch 後も pin した revision の OID/bytes は不変で `origin/main` のみ前進 | `file_remote_force_push_fetch_preserves_pinned_revision` (vcs06) Pass — local transport only; **認証付き http/ssh remote は含まない** | Pass | `file://` は認証・network を伴わない local transport — REAL remote/auth lane を Pass に繰り上げない |
| VCS-GIT-REAL-04 linked worktree index scope | linked `git worktree` での stage が元 worktree に bind した provider の index state に現れず、linked provider には自身の index generation で見える | `linked_worktree_index_scope_is_isolated` (vcs06) Pass | Pass | per-worktree index isolation only |
| VCS-GIT-REAL-* residual (authenticated http/ssh remote, real provider E2E, OS perms matrix) | — | not measured | **NotRun** | needs real remote + OS matrix |

## VCS-UI-01..05 — history/diff UI

Headless lane: `syn.vcs.view`/`syn.vcs.visual` ops on a real
`SynvelisApp` over an in-memory `VcsHistoryBackend` fixture
(`crates/synvelis-app/tests/vcs04_history.rs`,
`crates/synvelis-app/tests/vcs06_ui_matrix.rs`), plus the
workspace-layer `vcs_history_view`/`history_screen_spec` projections
(`crates/synvelis-workspace/tests/vcs04_history.rs`). Lane: headless
JSON/screen-spec projection only — never real GPUI, OS windows, IME,
or keyboard.

| Case | Expected | Observed | Status | Recovery/Rollback |
| --- | --- | --- | --- | --- |
| VCS-UI-01 fixed A/B + parent selection | pinned endpoints produce one shared ChangeSet; merge `after` records chosen parent | `ab_pin_produces_diff_and_merge_parent_choice` (app), `ab_pin_committed_nodes_produces_shared_changeset`, `merge_after_endpoint_records_parent_choice` (workspace) Pass | Pass* | read-only pins |
| VCS-UI-02 SideBySide/Focus view modes | `view_mode` switch is display-only over the same ChangeSet/Target | `view_mode_and_clear_selection_are_display_only` (workspace) Pass | Pass* | display-only, no requery |
| VCS-UI-03 two-window/dock | dock move / window detach preserves VCS view state headlessly; real OS two-window not measured | `dock_moves_and_two_window_detach_preserve_vcs_state` (workspace), `view_close_drops_vcs_state_and_ops_stay_read_only` (app) Pass; real OS window lane **NotRun** | Pass* | headless dock only |
| VCS-UI-04 Unknown/Stale/Partial never zero-change | cross-project committed pair → `overall:"unknown"` + issues, never `equal`/0-change; `Absent` asset bytes → `completeness:"Partial"` + `missing-asset`/`unresolved-source` issue rows mirrored into the read-only `vcs.issues` screen-spec table; staged pin with failed `index_generation` probe or absent backend → `freshness:"unknown"` + `freshness_reason`; live revision advance → `stale` | `cross_project_committed_endpoints_report_unknown_not_equal`, `absent_asset_bytes_mark_degraded_partial_with_issue_rows`, `staged_pin_freshness_is_unknown_when_index_probe_fails`, `staged_pin_freshness_is_unknown_without_backend` (`vcs06_ui_matrix.rs`, app) + `live_pin_reports_stale_after_revision_advances` (app), `live_endpoint_goes_stale_when_revision_advances`, `staged_endpoint_pins_and_detects_index_drift` (workspace), `missing_asset_blocks_equal_promotion`, `unknown_asset_status_is_unresolved_source` (vcs02) Pass | Pass* | fail-closed; issues verbatim |
| VCS-UI-05 keyboard/IME/a11y/real GUI | real GPUI input, IME composition, accessibility, native window evidence | no headless lane exists; requires real GPUI (#114) | **NotRun** (external gate) | — |
| VCS-UI lifecycle/read-only | kind-scoped open/close, foreign repo/bad params honest errors, no-backend status, screen spec read-only, ops never touch project/engine/transport | `history_projection_reports_backend_and_rows`, `staged_and_saved_endpoints_report_honestly`, `foreign_repository_and_bad_params_fail_honestly`, `no_backend_reports_status_and_refuses_history`, `open_close_lifecycle_is_kind_scoped`, `screen_spec_is_a_read_only_projection` (app) + `history_pages_and_node_selection`, `committed_endpoint_selector_resolves_once_and_rejects_foreign`, `no_backend_reports_status_but_live_still_pins`, `cancelled_ops_surface_cancelled_not_success`, `history_bound_refuses_oversized_page`, `remove_view_and_release_views_clean_vcs_state`, `vcs_ops_never_touch_project_engine_or_transport` (workspace) Pass | Pass* | — |

## VCS-APPLY-01..11 — apply selected change

Fixture: `vcs05_apply.rs` + `vcs06_apply_matrix.rs` +
`vcs06_monitoring_matrix.rs` + `vcs06_plugin_instance_matrix.rs` +
`vcs06_variant_matrix.rs`.
Lane: headless
`apply_selected` + real `DirectoryApplyJournal` on temp FS.

| Case | Expected | Observed | Status | Recovery/Rollback |
| --- | --- | --- | --- | --- |
| VCS-APPLY-01 selected apply + undo | apply commits once; exactly one undo step | `apply_added_track_commits_one_undo_step`, `apply_project_rename_only_touches_name`, `multi_change_apply_commits_as_single_undo_step` (vcs06, 2-change selection → 1 undo) Pass | Pass | undo/redo verified |
| VCS-APPLY-02 approval + CAS | empty ticket → Unapproved; stale revision → StaleRevision; fingerprint drift → FingerprintMismatch; wrong source identity → ChangeSetMismatch; unknown change id → UnknownChange | `unapproved_intent_fails_closed`, `stale_revision_fails_closed`, `fingerprint_drift_fails_closed`, `wrong_source_snapshot_identity_fails`, `unknown_change_id_fails_closed` Pass | Pass | live unchanged on every rejection |
| VCS-APPLY-03 fail-closed content | Removed → Unsupported; missing/unknown asset → MissingAsset/AssetUnknown; unsupported singleton field (ppqn) → UnsupportedField; absent target → TargetMissing; live ID collision → TargetConflict; unavailable plugin → MissingPlugin; Unknown/Partial changeset → NotApplicable | `removed_change_is_unsupported`, `missing_asset_fails_closed`, `unsupported_singleton_field_fails_closed`, `modified_change_on_absent_target_is_target_missing`, `added_change_with_live_id_collision_is_target_conflict`, `unavailable_plugin_binding_fails_closed`, `processor_changeset_with_unknown_opaque_state_is_not_applicable`, `degraded_endpoint_snapshot_fails_closed` (vcs05) Pass | Pass | all rejections leave live untouched |
| VCS-APPLY-04 replay/crash | same intent → Replayed, no double mutation; Pending-without-commit retries; ACK gap reconciles; **on-disk journal survives restart** | `second_apply_replays_receipt_without_double_mutation`, `pending_without_commit_retries_normally`, `ack_gap_reconciles_to_replayed` (vcs05), `directory_journal_survives_restart_and_replays` (vcs06, fresh `DirectoryApplyJournal` over same dir → Replayed) Pass | Pass | journal is the recovery record |
| VCS-APPLY-05 cancel | cooperative cancel → `Cancelled`, no mutation | `cancelled_intent_fails_closed_before_mutation` (vcs06) Pass | Pass | — |
| VCS-APPLY-06 independence | Saved HEAD / VCS index / git worktree untouched; no write before explicit apply | receipt `effects.untouched.*` asserted in every apply test; `directory_journal_*` confirms persisted receipt only Pass | Pass* | engine-apply flag stays false |
| VCS-APPLY-07 monitoring kinds | `TrackMonitorDecl`/`PunchMarks` の `Added`/`Modified` selection が typed entity transplant で適用され、`Removed` は fail-closed | `target_fingerprint` が両 kind で解決（旧来の `Unsupported` を返さない）; `Added` 2-change selection → `Applied`、live `monitoring.tracks`/`punch` が after と一致、1 apply = 1 undo step で undo/redo が monitoring 状態を往復 — `monitor_kind_added_selection_applies_typed_entities` (vcs06)・`monitor_decl_and_punch_apply_as_one_undo_step` (vcs05) Pass; `Modified` 適用 + 連続 undo が S1→S0 へ 1 step ずつ復帰 — `monitor_kind_modified_selection_applies_typed_entities` Pass; `Removed` → `ApplyError::Unsupported{kind, change: Removed, "removal changes are deferred (cascade design)"}`、journal `Failed`、live `monitoring` 不変（両 kind）— `monitor_kind_removed_selection_stays_fail_closed` Pass | **Pass** | `Removed` cascade は全 kind deferred のまま; `PluginInstance` apply は VCS-APPLY-09 で実装; 実 OS/GUI/RT lanes は NotRun |
| VCS-APPLY-08 journal FS fault (Windows) | journal record の排他 share-lock (`share_mode(0)`) / read-only attribute は mutation 前に typed `ApplyError::Journal` で失敗し、解除後は元の typed `UnsupportedField` に回復 | `locked_journal_record_fails_typed_before_mutation_and_recovers`, `readonly_journal_record_fails_typed_before_mutation_and_recovers` (vcs06, `#[cfg(windows)]`, PPQN 960→480 drift fixture, 実 `DirectoryApplyJournal`) Pass — Win32 NTFS のみ; POSIX 側は `#[cfg(windows)]` で **NotRun**（readonly/lock 意味論が異なるため別 lane） | Pass | journal record が recovery record; fault 解除で replay が元の typed failure を返す |
| VCS-APPLY-09 plugin-instance kind | `PluginInstance` の `Added`/`Replaced` selection が typed entity transplant で適用され、byte-faithful な persisted `PluginInstanceIdentity`（issued `PluginInstanceId` + pinned `PluginRef`）と monotone watermark reseed（`max(live, after)`）が行われ、`Removed`・presence 違反・entry↔binding 不整合・plugin unavailable は fail-closed | `target_fingerprint` が `PluginInstance` keyed-synthetic entity で解決 — `plugin_instance_change_is_on_apply_surface` (vcs02) Pass; `Added` selection → `Applied`、live entry が after の `{id=7, plugin}`/`watermark=8` と byte-faithful 一致（live mint の id=1 ではない）、1 apply = 1 undo step で undo/redo 往復 — `plugin_instance_added_selection_transplants_identity_verbatim` Pass; `Replaced`（capability bump rebind + `PluginDeclared` port stamp を同梱）→ `{id=9, plugin_b}`/`watermark=10` verbatim、undo で `{id=1, plugin_a}`/wm2 復帰 — `plugin_instance_replaced_selection_transplants_new_identity` Pass; `Removed` → `ApplyError::Unsupported{PluginInstance, Removed, "removal changes are deferred (cascade design)"}`、journal `Failed`、live store 不変 — `plugin_instance_removed_selection_stays_fail_closed` Pass; Processor change を伴わない `plugin` drift → write 後 `validate_against` が `ApplyError::Rejected`、live/journal 不変 — `plugin_instance_rebind_without_processor_change_fails_closed` Pass; `Replaced` on absent → `TargetMissing`、`Added` on present → `TargetConflict` — `plugin_instance_target_missing_and_conflict_fail_closed` Pass; after watermark < live（id-only `Replaced`）→ entry id は after 値・watermark は live 保持で never backward — `plugin_instance_watermark_never_moves_backward` Pass; plugin unavailable → `MissingPlugin` で preflight reject、processor/entry/undo 不変 — `plugin_instance_added_selection_rejects_unavailable_plugin` Pass; Applied receipt 喪失（ACK gap）後 retry → `Replayed`、store 再採番・二重 mutation なし — `plugin_instance_ack_gap_replays_without_double_mutation` Pass | **Pass** | `Removed` cascade は全 kind deferred のまま; divergent lineage の retired-id 衝突追跡（store 履歴化）は別設計; 実 OS/GUI/RT/plugin-host lanes は NotRun |
| VCS-APPLY-11 render_policy | real emitted render-policy change が Project singleton patch として opaque exact transplant され、presence branches・journal replay・undo/redo・fail-closed boundary が成立すること | `render_policy_real_emitted_change_applies_representative_presence_branches` (vcs06, policy v5) — real emitted change で absent→present / present→absent / present→different present が `Applied`、live policy が after と一致、retry が `Replayed`、1 undo/redo で before/after presence を往復。`render_policy_and_name_in_one_emitted_change_apply_atomically` — `name`+`render_policy` mixed evidence が 1 apply で atomic。`render_policy_stale_target_fingerprint_fails_closed` — drift で `FingerprintMismatch`。`render_policy_apply_with_missing_contextual_target_fails_closed` — missing contextual target で `TargetMissing`。`render_policy_nested_shape_is_rejected_without_partial_apply` — 内部 path shape で `UnsupportedField`。`render_policy_mixed_with_non_whitelisted_project_field_rejects_without_partial_apply` — ppqn 混在で部分適用なく拒否。fingerprint/payload は compare と同じ presence-aware canonical leaf を使う | **Pass** | capability implemented（synvelis#808）。`Some(Value::Null)` は persistence round-trip で `None` に collapse する現行 storage boundary のまま変更せず、real snapshot pipeline 経由の null-present presence round-trip は保証外。render policy の意味解釈・validation・render 実行、merge engine、実 OS/GUI/RT lanes は NotRun/対象外 |
| VCS-APPLY-10 variant_sets + comping kinds | variant/comp change selection の typed transplant（whole-entity CAS/fingerprint-guarded replay） | synvelis#513 で apply surface を拡張: `supported_kind` に `VariantSet`/`VariantBranch`/`TakeGroup`/`Comp`/`CompRegion`/`CompTransition` を追加し、`variant_changes_replay_through_apply_selected`・`variant_set_without_branch_changes_fails_closed` (vcs07)・`comping_changes_replay_through_apply_selected`（rcd_04、Added 6-change selection → `Applied`、registry 完全性 assert + region-only partial selection の fail-closed pin）Pass。`target_fingerprint` は新 kind を typed entity として解決。`Removed` は全 kind deferred のまま `ApplyError::Unsupported` | **Pass** | `Removed` cascade は依然 `Unsupported`（synvelis#513 で維持 disposition を ADR/設計に確定）。comp/clip domain の replay は whole-entity transplant が契約 — `CompOp` の選択的 replay は対象外。実 OS/GUI/RT/plugin-host lanes は NotRun |
| VCS-APPLY-REAL-* (real engine hot-swap, GUI approval UX) | — | not measured | **NotRun** | engine/GUI lanes external |

## VCS-RESTORE-01..11 — restore as new copy

Fixture: `vcs05_restore.rs` + `vcs06_restore_matrix.rs` +
`vcs06_monitoring_matrix.rs` + `vcs06_plugin_instance_matrix.rs` +
`vcs06_variant_matrix.rs` + `vcs06_render_policy_matrix.rs`. Lane: real temp
FS staging→manifest→readback→atomic rename; `DirSync` honestly reported.

| Case | Expected | Observed | Status | Recovery/Rollback |
| --- | --- | --- | --- | --- |
| VCS-RESTORE-01 publish+readback+replay | verified bundle publishes; envelope/HEAD/blobs/receipt readable; replay idempotent; source project/Git untouched | `restore_publishes_verified_new_copy` Pass | Pass | source invariants asserted |
| VCS-RESTORE-02 missing/degraded assets | MissingAsset fails closed, no dest; AllowDegraded publishes marked copy | `missing_asset_fails_and_leaves_no_destination`, `degraded_policy_publishes_marked_copy` Pass | Pass | degraded list in receipt |
| VCS-RESTORE-03 crash/resume/readback | interrupt mid-materialize → staging kept; resume → Published; tampered staged envelope → Validation, no dest; foreign manifest → StagingConflict; orphan staging → StagingConflict | `interrupted_staging_resumes_to_published`, `tampered_staging_fails_resume_and_keeps_destination_absent`, `foreign_staging_manifest_conflicts`, `orphan_staging_dir_conflicts` (vcs06) Pass | Pass | staging is the recovery record; `directory_sync: Unsupported` observed on Windows (honest, recorded) |
| VCS-RESTORE-04 plugin state | processors require plugin-state source (`PluginStateRequired`); manifest+blobs copied verbatim into `plugin-state/` | `processor_project_requires_plugin_state_source`, `plugin_state_manifest_and_blobs_are_copied` (vcs06, real `DirectoryPluginStateStore` round-trip) Pass | Pass* | real plugin *host* restore is NotRun |
| VCS-RESTORE-05 destination safety | existing dest → DestinationExists; relative/`CON`/`..` leaf → InvalidRequest; case-conflicting sibling → DestinationExists (lexical scan, FS-independent); low disk → LowDisk; cancel → nothing written | `existing_destination_fails_closed`, `unsafe_destinations_fail_before_any_write`, `low_disk_fails_closed`, `cancelled_restore_writes_nothing` (vcs05), `dotdot_leaf_is_rejected_before_any_write`, `case_conflicting_sibling_is_rejected` (vcs06) Pass | Pass | pre-write rejection verified |
| VCS-RESTORE-06 independent identity | new ProjectId ≠ source; stable IDs preserved; source Saved HEAD/Git index/worktree untouched | asserted in `restore_publishes_verified_new_copy` receipt effects Pass | Pass* | — |
| VCS-RESTORE-07 monitoring verbatim | decl (lane/arm/monitor/channel_map) + punch marks survive restore-as-copy verbatim; fork `project_id` only | `envelope.project.monitoring == source`（`monitoring.tracks` + `monitoring.punch` 全 field一致）— `restore_as_copy_preserves_monitoring_verbatim` (vcs06) Pass | Pass | — |
| VCS-RESTORE-08 plugin_instances verbatim | issued `PluginInstanceId`s + `project.plugin_instances` survive restore-as-copy verbatim (envelope readback pin) | `restore_as_copy_preserves_plugin_instances_verbatim` (vcs06_plugin_instance_matrix) Pass | Pass | — |
| VCS-RESTORE-09 staging FS fault (Windows) | staging `restore.json` の排他 share-lock (`share_mode(0)`) / read-only、staged `HEAD` の `FILE_SHARE_READ`-only hold は publish 前に typed `RestoreError::Io` で失敗し、staging 保持・dest 不在を確認、解除後 retry で `Published` | `locked_staging_manifest_fails_typed_and_resume_recovers`, `locked_staging_head_blocks_publish_rename_and_recovers`, `readonly_staging_manifest_is_rejected_before_publish` (vcs06, `#[cfg(windows)]`) Pass — Win32 NTFS のみ; POSIX 側は **NotRun**。dir 自体の read-only は Windows で信頼できる fault 境界にならないため対象ファイルを lock する設計 | Pass | staging manifest が resume record; fault 解除で `restore_as_copy` retry が publish |
| VCS-RESTORE-10 variant_sets verbatim | `variant_sets`（issued `VariantSetId`/`BranchId`・branch revision・`BranchContentRef`・`last_adopt`）が restore-as-copy で verbatim 保持され `project_id` のみ再採番 | `restore_as_copy_preserves_variant_sets_verbatim` (vcs06, schema v14) — synvelis#458 で `validate_set_shape` を `ProvenanceRule`（live op=`SameProject` / persisted oracle=`Persisted`）へ境界分割し、nested `VariantSet::origin`/`Branch::created_from` の `SnapshotIdentity` は source project を指す authored provenance として verbatim 保持。`RestoreOutcome::Published` + receipt `variant-set`/`branch` count + HEAD→snapshot→envelope readback で `variant_sets` map 全体の verbatim 等価・`origin`/`created_from.project_id` が source project を指すこと・`envelope.project.validate_references()` 成功を assert | **Pass** | `fork_project` は変更なし（provenance rewrite は設計上行わない — `project_id` のみ書き換えると digest/locator が指す source snapshot を falsify する）。既知の capability 限界: `BranchContentRef::Captured.payload_digest` の payload bytes は `BranchContentStore`（project bundle 外）にあり restore は fork 先へ複製しないため、復元 project での candidate 操作は `CandidateUnavailable` になりうる（#457 Deferred・本 slice 範囲外 — **2026-11 追記**: 当該残件の live owner は `scarecrow173/synvelis#517`（永続 BranchContentStore 本番配線）へ移管。#457 の Deferred scope は同 Issue で追跡継続 — **2026-11 最終更新（synvelis#517 で契約確定）**: `RestorePorts.branch_content` read port（`BranchContentStore` blanket impl）を追加し、snapshot の全 `Captured.payload_digest` を source store から digest 再検証付きで fork 先 `branch-content/<hex>` へ複製。port 不在・confirmed-absent は receipt `branch_content.unavailable` に列挙する `CandidateUnavailable` 正直 verdict（restore 自体は成功）。transport/digest 失敗は restore 失敗。`restore_as_copy_fork_copies_captured_branch_payloads` / `restore_as_copy_reports_unavailable_candidates_without_source`（sv517_render_wiring.rs）で pin） |
| VCS-RESTORE-11 render_policy verbatim | `render_policy`（opaque JSON）が restore-as-copy で verbatim 保持され `project_id` のみ再採番 | `restore_as_copy_preserves_render_policy_verbatim` (vcs06, schema v16 / render_policy since v15) — `RestoreOutcome::Published` + HEAD→snapshot→envelope readback で `render_policy` の JSON 等価・serialized bytes 等価を assert。project copy は `project_id` 再採番を除き source projection と一致。source project/revision/history/saved state 不変 | **Pass** | `restore_as_copy` が whole `Project` clone を行う現行実装で verbatim round-trip を実測。render policy の意味解釈・validation は対象外（opaque JSON のまま） |
| VCS-RESTORE-REAL-* residual (OS crash/power-loss durability, AV, real plugin host, consumer open) | — | not measured | **NotRun** | OS matrix + #219/#294。share-mode/readonly fault は process-level lock のみで OS crash durability を意味しない |

## VCS-COMPAT-01..04 — cross-gate compatibility

| Case | Expected | Observed | Status |
| --- | --- | --- | --- |
| VCS-COMPAT-01 schema compat (v5→current) | old snapshots project read-only; unknown/too-old rejected; no source rewrite | SNAP-05/06 rows Pass | Pass* |
| VCS-COMPAT-02 Gate A / consumer precision | AudioLens/consumer cross-check | not measured | **NotRun** (#219/#294) |
| VCS-COMPAT-03 CI evidence (#83) | CI-run evidence rows | 最新 covering run [43428177865](https://github.com/scarecrow173/synvelis/actions/runs/43428177865)（head `7c206289`・manual workflow_dispatch・2026-11-13）: **全 leg success**・evidence/ci-summary 両 gate green・vcs06 全 6 binary が ubuntu/windows/macos/msrv/rt-verify で実行・pass（windows leg の webdav TransientIo は非再現）。旧 run 42938180676 の windows failure は履歴として保存。証跡: `vcs-06-compat-evidence.md` | **Pass**（最新 covering run; 本 branch の新規行は merge 後の次回 dispatch 待ち = CI lane NotRun） |
| VCS-COMPAT-04 other OS (macOS/Linux) | same matrix on POSIX FS | hosted macOS verify leg は run 42938180676 で success 観測済みだが、製品 OS matrix 実機計測ではない。Windows-only run; `directory_sync` already reports `Unsupported` here | **NotRun** |

## Explicitly out of scope (never Pass)

- VCS Writer / 3-way semantic merge — unimplemented, **Blocked**.
- Variant-set apply surface transplant — synvelis#513 で実装済み
  （VCS-APPLY-10 **Pass**: `VariantSet`/`VariantBranch` +
  comping 4 kind の whole-entity typed transplant、`Removed` は
  deferred `Unsupported` のまま）。
- `restore_as_copy` on variant-set projects — repaired by
  synvelis#458 (VCS-RESTORE-10 **Pass**): nested provenance is
  preserved verbatim and accepted at the persisted boundary.
  Remaining capability limit: `BranchContentRef::Captured`
  payload bytes live in `BranchContentStore` outside the project
  bundle and are not copied to the fork destination, so candidate
  operations on the restored copy may report
  `CandidateUnavailable` (tracked under the #457 Deferred scope —
  2026-11 note: live owner is now `scarecrow173/synvelis#517`,
  persistent BranchContentStore production wiring; the #457
  Deferred residual tracks there).
  **2026-11 訂正（synvelis#517 着地）**: 上記の capability limit は
  #517 で解消済み。`RestorePorts.branch_content` 経由で全
  `Captured.payload_digest` を source store から digest 再検証
  付きで fork 先へ複製する契約が確定し、残る
  `CandidateUnavailable` は port 不在・confirmed-absent の場合
  のみ（receipt `branch_content.unavailable` に列挙）。詳細は
  VCS-RESTORE-10 row の最終更新を参照。
- render_policy semantic diff coverage — implemented in this slice
  （VCS-DIFF-12 **Pass**、policy v5）: `ProjectMetaAdapter` が
  render_policy を presence-aware opaque exact leaf として比較し
  render-policy-only 差分は deterministic typed change。
  merge engine guard `render-policy-not-in-vcs02-projection` の整理は
  merge engine 側の残件（本 slice 非目標）。
- render_policy apply surface — **Pass**（VCS-APPLY-11、synvelis#808）:
  real emitted typed change から opaque exact transplant が成立。
  `Some(Value::Null)` persistence collapse は storage boundary として
  保証外に明記し、merge engine / render 実行は引き続き対象外。
- Additional VCS providers (non-git) — **Unsupported** in this slice.
- Real GUI/IME/two-window (#114), native plugin dock (#176), RT/device,
  consumer/precision (#219/#294), CI gate (#83) — **NotRun**.

## New fixture files (this change)

- `crates/synvelis-project/tests/vcs06_diff_matrix.rs` — 5 tests
- `crates/synvelis-project/tests/vcs06_apply_matrix.rs` — 10 tests
  (+2 Windows journal FS fault on `test/97-vcs06-real-git-fs-fault`)
- `crates/synvelis-project/tests/vcs06_restore_matrix.rs` — 11 tests
  (+3 Windows staging FS fault on `test/97-vcs06-real-git-fs-fault`)
- `crates/synvelis-project/tests/vcs06_monitoring_matrix.rs` — 6 tests
  (monitoring-domain: VCS-DIFF-09/10・VCS-APPLY-07・VCS-RESTORE-07;
  VCS-APPLY-07 は apply surface 拡張 slice で supported-apply +
  Removed fail-closed の 3 test へ再構成)
- `crates/synvelis-project/tests/vcs06_plugin_instance_matrix.rs` —
  9 tests（VCS-RESTORE-08 restore-as-copy verbatim + VCS-APPLY-09
  plugin-instance apply surface 8 test: byte-faithful transplant・
  monotone watermark reseed・Removed/presence/oracle/plugin-
  availability fail-closed・ACK-gap replay）
- `crates/synvelis-project/tests/vcs06_variant_matrix.rs` —
  3 tests（VCS-DIFF-11 variant_sets diff の typed-change pin
  2 test — synvelis#457 で Blocked gap pin から flip — +
  VCS-RESTORE-10 restore-as-copy verbatim provenance pin 1 test、
  schema v14 `variant_sets` — synvelis#458 で Fail pin から
  `Published` + envelope readback へ flip）
- `crates/synvelis-project/tests/vcs06_render_policy_matrix.rs` —
  9 tests（VCS-DIFF-12 render_policy typed-change pin 2 test +
  VCS-RESTORE-11 restore-as-copy verbatim pin 1 test +
  VCS-APPLY-11 safe-apply capability 6 test — synvelis#808:
  representative presence branches + journal replay/undo/redo、
  name 混在 atomic apply、stale fingerprint、missing contextual
  target、nested unsupported shape、non-whitelisted field partial-
  apply rejection、schema v15 `render_policy`）
- `crates/synvelis-project/tests/vcs02_render_policy_diff.rs` —
  6 tests（VCS-DIFF-12 補強: AB/BA deterministic typed change +
  policy v5・presence/null encoding-level 契約・persistence
  boundary 正直 pin・opaque exact leaf・pre-v15 migration ladder
  true absence・Project domain exclusion — 本 slice で新規）
- `crates/synvelis-project/tests/vcs07_variant_diff.rs` —
  7 tests（VCS-DIFF-11 補強: variant-only `Different` +
  policy v4・presence typed change・adopt swap・content ref
  swap・domain exclusion・cross-kind collision ambiguous・
  apply fail-closed — synvelis#457）
- `crates/synvelis-library/tests/vcs06_git_matrix.rs` — 7 tests
  (+4 real-git rows on `test/97-vcs06-real-git-fs-fault`:
  gc/pack-refs/repack・pruned RevisionGone・file:// remote
  force-push+fetch・linked worktree index scope)
- `crates/synvelis-app/tests/vcs06_ui_matrix.rs` — 4 tests (VCS-UI-04 lane)

The original 34 pass on Windows/rustc 1.99.0 via `cargo test`
(supplemental; canonical `mise run test` result recorded in the
PR). The 9 rows added by `test/97-vcs06-real-git-fs-fault` pass on
Windows/rustc 1.99.0 via `mise run test synvelis-library` /
`mise run test synvelis-project` (exit 0, all suites green).
