---
id: "TSPEC-Sv128Tim04UndoHistoryProvenance01"
type: "test-spec"
status: "approved"
title: "sv128 TIM-04 undo/history provenance metadata foundation test spec"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/tim04-undo-history-provenance.md"
    - "docs/designs/tim04-undo-history-provenance.md"
---

# sv128 TIM-04 undo/history provenance metadata foundation test spec

## Purpose

undo/redo history content provenanceが、content revision、saved head、canonical content digest、manifest correlationを fail-closed に保持することを検証する。driverは lease内の headless/in-memory/directory fixtureに限定し、real ABI fixture、外部process、GUIへ依存しない。

## Rules

- R1: apply/undo/redoで `Project` snapshotと provenanceが一体に移動し、live revisionが前進し、空 stackが `Ok(false)` のままである。
- R2: `content_revision` は undo後の live revisionへ偽装せず、saved revision/headは exact saved relationだけを表す。
- R3: canonical digestは deterministicで、`id_watermark`差では変わらず、content差では変わる。digestは補助 evidenceであって equality/save/exactness証拠へ昇格しない。
- R4: unique valid schema v1 manifestが存在し、save outcome receiptと矛盾しない場合だけ `selected`。`Published` では receiptの name/digest一致が必須で、capture未実行や quality rejectは pre-existing unique manifestと矛盾しないが、capture/publish failure receiptは publish完了を証明できないため一致 objectだけでは `selected` にしない。foreign/wrong revision/wrong headは対象外、複数 valid matchは `ambiguous`、malformed/unsupported/corrupt/metadata missing/malformed ordering metadata/scan missing/scan failureは `unknown`。
- R5: unsaved editを savedと表示しない。`NotCaptured` は scan完了かつ一致 candidateなしの evidenceに限定し、scan不能や receipt/scan矛盾と区別する。
- R6: app production save orderingを保ち、save outcomeと scanを provenanceへ反映する。capture/publish failureや ambiguityを project save failureや `selected` へ読み替えない。
- R7: `ProjectSession::undo/redo` の boolと engine/control notificationを変えない。recording transaction sealing semanticsは full workspace regressionで非回帰を確認する。provenance APIは additive read surfaceで runtime restorationを示さない。
- R8: load/new_at_revisionでは provenanceを resetし、旧 project/sessionの save provenanceを漏らさない。`history_states()` の item typeと順序を変えない。

## Cases

| case ID | driver | oracle |
| --- | --- | --- |
| TIM04-UH-PROJ-01 | `synvelis-project/tests/tim04_undo_history_provenance.rs` | applyで積んだ undo entryが revision/digest/statusを持ち、redo clear、undo/redo swap、empty stackが設計どおり。 |
| TIM04-UH-PROJ-02 | 同上 | saved revisionの contentへundoで戻ると saved head/digest/selected manifestが読め、live revisionは前進する。 |
| TIM04-UH-PROJ-03 | 同上 | unsaved editは `Unsaved`、positive no-captureと scan absentは `NotCaptured`/`Unknown` に分かれる。 |
| TIM04-UH-PROJ-04 | 同上 | unique valid manifestが save outcome receiptと矛盾しない場合だけ `Selected`。`Published` では receipt name/digest一致が必須で、receipt欠損/不一致、capture/publish failure receipt、foreign/wrong revision/wrong headは selectedにしない。 |
| TIM04-UH-PROJ-05 | 同上 | 複数 valid matchは ordered candidateでも `Ambiguous`。timestamp/file name/digest/enumeration order/ordering keyで provenance selectedへ昇格しない。 |
| TIM04-UH-PROJ-06 | 同上 | malformed bytes、unsupported schema、name mismatch、missing head、malformed ordering metadata、scan failureが `Unknown` で panic/silent successしない。 |
| TIM04-UH-PROJ-07 | 同上 | digestが watermark差で不変、content差で変化し、load/new_at_revision baselineが設計どおり resetされる。 |
| TIM04-UH-PROJ-08 | `controller_store` 回帰 | `history_states()` の item type、undo oldest-first→redo順、atomicity/save/reload/schema oracleが非回帰。 |
| TIM04-UH-WS-01 | `synvelis-workspace/tests/tim04_undo_history_provenance.rs` | undo/redo boolと engine notification回数が非回帰で、additive provenanceが同じ modelを返す。control notificationと recording sealingは `mise run test synvelis-workspace` regressionで確認する。 |
| TIM04-UH-APP-01 | `synvelis-app/tests/tim04_undo_history_provenance.rs` | production saveで unique publishが live provenanceへ `Selected` として反映される。project/sidecar/VCS file後のcapture orderingは TIM04-UH-APP-04 と併せて確認する。 |
| TIM04-UH-APP-02 | 同上 | capture未実行（`processors_empty`）が project save成功のまま `NotCaptured` provenanceになり、saved/provenanceを捏造しない。 |
| TIM04-UH-APP-03 | 同上 | 同一 revision/headの複数 valid manifestは save receiptを失敗へ変えず、provenanceは `Ambiguous` になる。 |
| TIM04-UH-APP-04 | `tim04_save_path_wiring` 回帰 | 既存 save ordering、receipt JSON、CAS conflict、capture非回帰。capture/publish failureを project save failureや provenance selectedへ読み替えない。 |
| TIM04-UH-APP-05 | `synvelis-app/tests/tim04_undo_history_provenance.rs` | plugin-state store failureでも project save成功のまま、scan failureが `Unknown` evidenceとなり `Selected` へ昇格しない。 |
| TIM04-UH-REG-01 | consumer regression | `plugin_state`、`tim04_vcs_history_manifest_correlation`、`tim04_project_switch_reattach`、`ui_ops` が非回帰。 |

## Evidence schema

machine-readable evidenceは `evidence/sv128/tim04_undo_history_provenance.jsonl` とする。各行は `case`、`driver`、`verdict`、`observed`、`environment`、`canonical` を持ち、`Pass`/`Fail`/`NotRun`/`Unsupported`/`InfrastructureFailure` を区別する。人間向け summaryは `evidence/sv128/tim04-undo-history-provenance.md` に記録する。timeout/inconclusive/ignored/artifact-dependent laneは coverageや Passに数えない。

## Verification lanes

canonical laneは Dispatch指定の22件とする。cargo直接実行は補助証拠（canonical=mise）と明記する。

```sh
mise run fmt-check
mise run check synvelis-project
mise run lint synvelis-project
mise run test synvelis-project --test tim04_undo_history_provenance
mise run test synvelis-project --test controller_store
mise run test synvelis-project --test plugin_state
mise run test synvelis-project --test tim04_vcs_history_manifest_correlation
mise run test synvelis-project
mise run check synvelis-workspace
mise run lint synvelis-workspace
mise run test synvelis-workspace --test tim04_undo_history_provenance
mise run test synvelis-workspace
mise run check synvelis-app
mise run lint synvelis-app
mise run test synvelis-app --test tim04_undo_history_provenance
mise run test synvelis-app --test tim04_save_path_wiring
mise run test synvelis-app --test tim04_project_switch_reattach
mise run test synvelis-app --test ui_ops
mise run test synvelis-app
mise run test-project-real-fs
mise run test-rt
mise run check-headless-deps
```

ローカル検証は変更範囲の検証であり、merge後の main SHAに対する統合検証とは区別する。headless Passを、実 plugin ABI、Windows virtual-first製品受入、3OS final acceptance、GUI/EXT-L3の Passと読み替えない。
