---
id: "TSPEC-Sv128Tim04RestoreAtAttach01"
type: "test-spec"
status: "approved"
title: "sv128 TIM-04 restore-at-attach test spec"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/tim04-restore-at-attach.md"
    - "docs/designs/tim04-restore-at-attach.md"
---

# sv128 TIM-04 restore-at-attach test spec

## Purpose

boot/project-open/project-reload の fresh attachで、保存済み plugin-state manifestが canonical selectionと Standard admissionを通り、production lifecycle pathで runtime instanceへ適用されることを検証する。direct port restoreを production restoreとみなさない。real ABI、GUI、外部プロセス、commercial pluginには依存しない。

driverは `crates/synvelis-project/tests/tim04_restore_at_attach.rs` と `crates/synvelis-app/tests/tim04_restore_at_attach.rs` とする。既存 `plugin_state`、`tim04_vcs_history_manifest_correlation`、`tim04_project_switch_reattach`、`tim04_save_path_wiring`、undo/history provenance testsは非回帰である。

## Rules

- R1: 保存済み projectを open/reloadすると、project_id/revision/head/ordering keyが一致する manifestが選択される。
- R2: byte apply前に stable identityと blob digestが検証され、missing/corrupt/unsupported/capture failureが empty successにならない。
- R3: production executorは stop/deactivate/restore/re-enumerate/activate/startの順を使い、direct port restoreだけを成功としない。
- R4: rollback不能、plugin stoppedのまま、partial restore、parameter enumeration mismatchを exact/restoredへ昇格しない。
- R5: `project_new` の saved manifest不在は typed no-opであり、open/reloadの missing/corrupt/failureと区別する。
- R6: 複数候補は完全な duplicate-free ordering key total orderがある場合だけ最高keyを選ぶ。legacy unordered/mixed、duplicate key、total ordering不在は fail-closedである。
- R7: capture/publish失敗や project HEADだけ進んだ状態は stale successにならず no correlated manifest等の typed verdictになる。
- R8: artifact unavailable/no endpoint/unsupportedは typed receiptであり、empty successではない。
- R9: reattach receiptで endpoint rebind/catch-up publishと state bytes re-applyが区別される。project operation成功・reattach成功・state restore成功を1つのbooleanに潰さない。
- R10: copy materialize、undo/history provenance、save path wiringの既存 semanticsを変えない。
- R11: RT callbackから restore/filesystem IOを行わない。
- R12: metadataの存在だけを runtime restoration成功とみなさない。test oracleは restore hookまたは独立に読んだ state bytesを観測する。

## Cases

| case | driver/oracle |
| --- | --- |
| TIM04-RAA-P01 | ordering keyを持つ複数候補から最高keyを選択する |
| TIM04-RAA-P02 | legacy unordered/mixed duplicate keyは fail-closed selection failureになる |
| TIM04-RAA-P03 | `prepare_restore_with_policy` が verified bytes planを返し、restore hookを呼ばない |
| TIM04-RAA-P04 | missing/corrupt blobが `Missing`/`Corrupt` の typed skipになる |
| TIM04-RAA-P05 | stable identity mismatchが `NeedsRebind` になり bytesを applyしない |
| TIM04-RAA-A01 | saveした projectの reloadで restore hookへ saved bytesが届き、receiptが `restored` になる |
| TIM04-RAA-A02 | openでも同じ selection/admission/execution/receipt語彙を使う |
| TIM04-RAA-A03 | `project_new` が typed no-op `new_project_no_saved_state` を返す |
| TIM04-RAA-A04 | manifest不在 projectの open/reloadが `no_candidates` または `no_correlated_manifest` の typed skipになる |
| TIM04-RAA-A05 | corrupt blobが failed/degraded receiptになり `restored` にならない |
| TIM04-RAA-A05b | BestEffort capture qualityが applyされても overall `restored` に昇格せず `degraded/capture_quality_degraded` になる。bytes適用自体は独立oracleで観測する |
| TIM04-RAA-A05c | mixed Unsupported partial continuityが overall `restored` に昇格せず `degraded/partial_restore` になり、apply/skip両方をrecord単位で観測する |
| TIM04-RAA-A06 | stateless/unsupported pluginが empty successや exactに昇格しない |
| TIM04-RAA-A07 | artifact/endpointなしで `artifact_unavailable` または `endpoint_unavailable` になる |
| TIM04-RAA-A08 | receiptの `state_restore` が additiveに存在し、revision publishと区別される |
| TIM04-RAA-N01 | `tim04_project_switch_reattach` の既存 receipt contractが regressしない |
| TIM04-RAA-N02 | `tim04_save_path_wiring` の save/capture orderingと receiptが regressしない |
| TIM04-RAA-N03 | `tim04_vcs_history_manifest_correlation` の copy semanticsが regressしない |

## Evidence schema

machine-readable evidenceは `evidence/sv128/tim04_restore_at_attach.jsonl`、人間向け summaryは `evidence/sv128/tim04-restore-at-attach.md` とする。1 row 1 objectとし、`event`、`case`、`driver`、`verdict`、`lane`、`os`、`arch`、`synvelis_sha`、`observed` を基本 keyとする。selection/admission/execution/receiptは additive keyで記録する。

canonical laneは `mise run ...` とする。cargo直接実行は補助証拠と明記し、canonical Passの代替にしない。Passは実コマンドが exit 0で、対象 testが skip/ignored/artifact absentなしに実走した場合だけ記録する。timeout/inconclusiveは coverageに数えない。
