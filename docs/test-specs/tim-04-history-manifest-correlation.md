---
id: "TSPEC-Tim04HistoryManifestCorrelation01"
type: "test-spec"
status: "approved"
title: "TIM-04 history manifest correlation test spec"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 history manifest correlation test spec

## Purpose

restore-as-copy が対象 snapshot に相関する immutable plugin-state manifest を選び、source HEAD の新しい manifest を historical snapshot へ混ぜないことを検証する。mock/in-memory/directory store と headless fixtureだけを使い、real ABI fixture、外部 process、GUI には依存しない。

## Rules

- R1: source HEAD が新しい manifest へ進んだ後、古い historical snapshot の copy は snapshot revision に相関する古い manifest bytesと blob bytesを選ぶ。
- R2: 対象 snapshot が現在 HEAD と同じ correlation keyを持つ場合、既存 copy restoreと同じ manifest が選ばれる。
- R3: `Saved` locator は canonical head から導いた revisionと `project_head` の両方を照合する。`Live` は revision、`Recovery` は canonical checkpoint から導いた revisionだけを照合する。
- R4: project_id mismatch、project_revision mismatch、project_head mismatch、candidate 0件、ambiguous candidates は成功にならない。
- R5: invalid manifest name、content-derived digest mismatch、corrupt manifest bytes、unsupported schema version は成功にならない。
- R6: referenced blob missing と blob digest mismatch は publish 前の fail-closed error であり、不完全 bundle を成功と報告しない。
- R7: `VcsStaged`/`VcsCommitted` や stable revision を導けない checkpoint は推測で copy せず typed unsupported になる。
- R8: source store の mutable HEAD と immutable manifest bytesは copy で変わらない。destination plugin-state HEAD は selected historical manifest を指す。
- R9: `host_runtime_instance`/`graph_generation` は correlation keyに入らない。`descriptor`/`version`/`capability_revision` の stable identity enforcement は PR #711 の restore admission testsで非回帰を示し、本 sliceが弱めない。
- R10: plugin instance identity/stable ID preservation の既存意味論を変えない。

## Cases

`crates/synvelis-project/tests/plugin_state.rs` では、in-memory/directory store が HEAD 1件だけでなく複数 immutable manifest を列挙し、HEAD更新後も古い object を readback できることを確認する。fault-injection storeと既存 save/restore/permission/indeterminate testsで Standard restore API と HEAD/readback semantics の非回帰を確認する。

`crates/synvelis-project/tests/vcs06_restore_matrix.rs` では、historical Live/Saved copy、current HEAD non-regression、mismatch matrix、ambiguous/corrupt candidate、unsupported locator、source HEAD unchanged、staged destination HEAD selection を確認する。さらに `copy_restore_rejects_invalid_candidates_and_blob_failures_fail_closed` が copy restore publish path の direct oracle として、invalid manifest name、content-derived digest mismatch、unsupported schema version、referenced blob missing、blob digest mismatch を観測し、いずれも destination bundle を publish しないことを確認する。Standard restore の blob corruption/missing test はこの copy publish evidence として転用しない。

`crates/synvelis-project/tests/vcs06_plugin_instance_matrix.rs` では、historical manifest selection を有効にした copy でも `Project::plugin_instances` と stable IDs が verbatim に保たれることを確認する。

## Evidence schema

`evidence/sv128/tim04_history_manifest_correlation.jsonl` は JSONL とし、各行は `case`、`driver`、`verdict`、`detail`、`observed`、`environment` を持つ。`environment` には対象 SHA、OS/arch、toolchain、ruviform resolved rev、canonical か補助証拠かを記録する。`mise run fmt-check` の Windows `os error 206` は InfrastructureFailure として記録し、Pass に読み替えない。real ABI、GUI/EXT-L3、production Undo/History UI、最終製品受入は実行しない場合 `NotRun` または `Unsupported` と理由を記録する。
