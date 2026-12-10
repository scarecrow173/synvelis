---
id: "TSPEC-Sv128Tim04UndoRuntimeReapply01"
type: "test-spec"
status: "approved"
title: "sv128 TIM-04 undo/redo runtime re-apply test spec"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  verifies:
    - "docs/specs/tim04-undo-runtime-reapply.md"
    - "docs/designs/tim04-undo-runtime-reapply.md"
---

# sv128 TIM-04 undo/redo runtime re-apply test spec

## Purpose

production `syn.project.undo` / `syn.project.redo` op pathで runtime re-applyが conditional、fail-closed、非vacuousであることを検証する。driverは `crates/synvelis-app/tests/tim04_undo_runtime_reapply.rs` とし、real ABI fixture、GUI、外部プロセスへ依存しない。

## Rules

- R1: undoとredoを別 event kindとして少なくとも1回ずつ production op pathから実行する。
- R2: boolean `undone`/`redone`だけを Pass根拠にしない。byte-level、receipt-level、endpoint-level、independent lifecycle evidenceを見る。
- R3: negative oracleでは intended reasonで no-apply/typed failureになることを確認し、fault未発生を Passにしない。
- R4: restore hook bytesは fixture pluginの independent logで観測する。receipt self-reportだけで byte適用を主張しない。
- R5: fault前 positive read/controlと fault注入操作の成功を観測する。
- R6: skip/ignored/artifact absent/timeout/inconclusiveを Passに数えない。

## Oracle matrix

| case | production fixture | expected observation |
| --- | --- | --- |
| D01 | recreationを伴わない project metadata content editをundo | before/after endpoint identity一致、create count不変、restore hook0、`no_recreation` |
| D02 undo | saved exact-eligible processorを削除してundo | event kind `undo`、revision/generation前進、endpoint replacement、saved bytes byte一致、stop→deactivate→restore→enumerate→activate→start、verdict `restored` |
| D02 redo | insertionをundoしてredo | event kind `redo`で同じ byte/receipt/lifecycle evidence。undo結果を転用しない |
| D03 | idealは valid manifest + valid provenance + live binding mismatch | production fixtureは現行 endpoint identity binding制約により Unsupported/NotRun。unit admission oracleと分離する |
| D04 | 複数 valid manifestが同一 saved revision/headへ correlation | `undo_redo_manifest_ambiguous`、ordering推測なし、bytes不到達 |
| D05 missing | valid selected manifestの blobを削除 | `blob_missing`、pre-execution skip、bytes不到達 |
| D05 corrupt | blob bytesを digest不一致へ変更 | `blob_corrupt`、pre-execution skip、bytes不到達 |
| D08 | restore後だけ re-enumerate Err | bytes到達後、`reenumerate_parameters`で停止、activate/start未到達、rollback unavailable、content success分離 |
| N01 | attach-time restore非回帰 | `tim04_restore_at_attach`と `tim04_project_switch_reattach` が従来分類を維持する |

## Fixture construction

production captureは active processing instance上では BestEffortになり得る。D02 positive fixtureでは、まず production saveで manifest/blobを生成し、同じ state bytesを持つ exact-eligible qualityの immutable candidateを別manifestとして publishし、unchanged contentの no-capture saveで visible candidateを provenanceへ再照合する。manifest bytesを改竄して provenance digest mismatchを作る方法は使わない。

D03の production fixture制約は designのとおりであり、unit-only oracleを production integration Passとして計上しない。

## Canonical lanes

正本は task specの lane表とする。少なくとも app/project/workspaceの check/lint/test、focused undo runtime lane、restore-at-attach/project-switch非回帰、`test-rt`、`check-headless-deps` を実行し、実行できない laneは理由付きで NotRun/Unsupported/InfrastructureFailureとする。direct cargoは補助証拠と明記し、canonical Passの代替にしない。
