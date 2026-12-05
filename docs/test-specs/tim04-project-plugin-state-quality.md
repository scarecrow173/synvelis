---
id: "TEST-TIM04ProjectPluginStateQuality128"
type: "test-spec"
status: "active"
title: "TIM-04 project plugin-state quality matrix verification"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  verifies: ["docs/specs/tim04-project-plugin-state-quality.md"]
  related: ["docs/designs/tim04-project-plugin-state-quality.md"]
---

# TIM-04 project plugin-state quality matrix verification

## 直接 oracle

| Case群 | テスト | 独立 oracle |
| --- | --- | --- |
| save quality/failure matrix | `save_quality_failure_matrix_is_typed_and_fail_closed` | quality 3 class、Unsupported、`CaptureFailed`/`Timeout`/`PermissionDenied`/`Crashed` × Standard/Strict。manifest/receipt/summary、blob-less outcome、HEAD/manifest/blob 集合を観測する。 |
| save quality 保存 | `standard_save_records_all_quality_classes_and_publishes`、`strict_save_accepts_exact_quality`、`strict_save_rejects_degraded_and_publishes_nothing` | Standard が degraded evidence を保存し、Strict が exact 以外を publish 前に拒否する。 |
| restore matrix | `restore_failure_matrix_distinguishes_port_blob_and_store_faults` | valid control、plugin-port failure、corrupt/missing blob、`BlobRead`/`ManifestRead`/`HeadRead` denial を typed に区別し、壊れた bytes が port へ届かない。 |
| Strict blob integrity | `strict_restore_blob_integrity_matrix_is_fail_closed_before_mutation`、`strict_restore_reports_blob_faults_alongside_quality_admission_failures`、`strict_restore_aggregates_multiple_blob_integrity_failures`、`standard_restore_blob_faults_remain_conditional_per_record` | Strict は mutation 前に `BlobCorrupt`/`BlobMissing` admission failure、Standard は per-record outcome。 |
| permission/indeterminate | `permission_denied_save_matrix_protects_previous_state`、`permission_denied_restore_matrix_is_typed_and_fail_closed`、`indeterminate_blob_publish_with_denied_readback_is_unreconciled_and_fail_closed`、`indeterminate_head_update_with_denied_readback_never_becomes_success` | publish/read denial、indeterminate publish、denied readback を成功へ昇格しない。 |
| copy restore quality | `copy_restore_quality_matrix_preserves_typed_evidence`、`copy_restore_preserves_records_quality_and_digests` | test-local immutable copy/readback で quality、failure kind、blob bytes/digest、manifest bytes/digest、Strict/Standard 判定を維持する。copy 先 corrupt/missing は成功へ昇格しない。production `restore_as_copy` 機構そのものの証拠ではない。 |
| Undo/History preservation | `undo_redo_history_snapshots_do_not_mutate_plugin_state_evidence` | project undo/redo/history snapshot が独立した plugin-state HEAD/manifest/blob/manifest bytes/entries/port 呼出しを変えない no-coupling smoke oracle。production Undo/History UI や composition-root wiring が存在しないため、結合済み production 経路の証拠ではない。 |
| HEAD advance | `copy_history_matrix_head_advance_preserves_old_immutable_manifest`、`stores_enumerate_immutable_manifests_after_head_advances` | mutable HEAD が進んでも旧 immutable manifest を読める。 |

## 非退行 lane

canonical lane は次のとおり。結果、対象 SHA、OS/Arch、toolchain、ruviform resolved rev、exit code は `evidence/sv128/tim04-project-plugin-state-quality.md` と `evidence/sv128/tim04_project_plugin_state_quality.jsonl` に記録する。

```sh
mise run fmt-check
mise run check synvelis-project
mise run lint synvelis-project
mise run test synvelis-project --test plugin_state
mise run test synvelis-project --test store_publish
mise run test synvelis-project --test head_cas
mise run test synvelis-project --test vcs06_restore_matrix
mise run test synvelis-project --test tim04_vcs_history_manifest_correlation
mise run test synvelis-project --test recipe_eligibility
mise run test synvelis-project
mise run test-project-real-fs
mise run test-rt
mise run check-headless-deps
```

`vcs06_restore_matrix` と `tim04_vcs_history_manifest_correlation` は lease 外 implementation の copy restore correlation 非退行 laneである。これらの Pass を production Undo/History UI や composition-root wiring の Pass とみなさない。直接 cargo/rustfmt を使った場合は補助証拠（canonical = mise）と明記する。

`*-full`、Feature Matrix、MSRV、3OS、GUI/EXT-L3、real ABI artifact lane は本 slice の日常必須検証に含めない。Windows で `fmt-check` がコマンド長制限 `os error 206` になる場合は InfrastructureFailure とし、package-scoped rustfmt を補助証拠として区別する。

## 2026-12-05 実走結果

最新の対象 head と個別 exit code は `evidence/sv128/tim04-project-plugin-state-quality.md` を正本とする。canonical lane は `fmt-check` だけが Windows command line 長 `os error 206` の InfrastructureFailureで、package-scoped rustfmt（補助証拠、canonical = mise）は Pass。check/lint/plugin_state/store_publish/head_cas/copy correlation/recipe/package/real-fs/RT/headless-deps laneは Pass。
