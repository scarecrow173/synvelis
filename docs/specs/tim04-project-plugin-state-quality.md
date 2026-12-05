---
id: "SPEC-TIM04ProjectPluginStateQuality128"
type: "spec"
status: "active"
title: "TIM-04 project-side plugin-state quality matrix"
created: "2026-12-05"
updated: "2026-12-05"
owners: ["scarecrow173"]
relations:
  source: ["https://github.com/scarecrow173/synvelis/issues/128"]
  related:
    - "docs/specs/tim-04-plugin-state-snapshot-consistency.md"
    - "docs/specs/tim-04-restore-admission.md"
    - "docs/specs/tim-04-vcs-history-manifest-correlation.md"
    - "docs/specs/sv128-tim04-rcp01-recipe-eligibility.md"
---

# TIM-04 project-side plugin-state quality matrix

Issue #128 のうち、`evidence/sv128/tim04-rcp01-recipe-eligibility.md` が残件とした project-side headless matrix を対象にする。本仕様は `synvelis-project` の mock/in-memory/directory-store 境界に限定し、実 ABI、production composition、GUI、offline render、3OS 製品受入を含めない。`Refs #128` の partial slice であり、Issue #128 を close しない。

## 責務境界

`StateCaptureQuality`、`PluginStateFailureKind`、`PluginStateStoreOperation`、`PluginStateStorePublishEffect`、restore outcome は別々の型として観測する。`CaptureMode` は要求であり達成品質ではない。`BestEffort` を exact-eligible に昇格させず、blob を持たない outcome に empty/zero/fake digest を作らない。表示文字列や debug 文字列ではなく、manifest、receipt、summary、store 集合、port 呼出しで判定する。

## Save matrix

少なくとも次の組合せを `Standard`/`Strict` で区別して検証する。

| 入力 | 必須観測 |
| --- | --- |
| `Coordinated`/`Quiescent`/`BestEffort` | outcome、blob digest/bytes、summary の分類が一致する。`BestEffort` は Strict で fail-closed。 |
| `Unsupported` | typed `Unsupported` が残り、blob-less である。Strict は publish しない。 |
| `CaptureFailed`/`Timeout`/`PermissionDenied`/`Crashed` | typed failure kind が残り、blob-less である。Strict は publish しない。 |

Strict save が拒否した場合は HEAD/manifest/blob 集合が保存前のままであること。Standard save は degraded/failed を exact 成功と偽らず、manifest/receipt/summary に残すこと。

## Restore/reload matrix

少なくとも valid blob control、plugin-port 由来の `CaptureFailed`/`Timeout`/`PermissionDenied`/`Crashed`、blob digest mismatch、blob missing、`BlobRead`/`ManifestRead`/`HeadRead` permission denial を区別する。corrupt/missing/unreadable blob bytes は plugin port へ渡さない。

Strict restore は quality、live coverage、duplicate record、count consistency、stable binding identity に加え、captured blob の存在と digest を plugin mutation 前に検査する。既知の corrupt/missing blob を含む manifest は typed `BlobCorrupt`/`BlobMissing` admission failure で拒否し、partial mutation しない。Standard restore は既存の conditional per-record semantics を維持する。explicit-manifest restore が `HeadRead` を呼ばない場合は NotApplicable であり、呼出し semantics を変えて matrix を埋めない。

## Persistence fault interaction

`BlobPublish`/`ManifestPublish`/`HeadUpdate` denial、indeterminate publish、denied readback を成功・確定失敗・未 reconcile と混同しない。既存の fail-closed/readback reconcile 意味論を非退行 matrix として記録する。

## Undo/History/Copy Restore quality preservation

project undo/redo/history snapshot は plugin-state manifest/blob を直接 mutate しない。manifest の `project_revision`、`project_head`、quality、failure kind、digest は immutable evidence として変わらない。immutable store copy/readback 後も quality、failure kind、blob bytes/digest、manifest bytes/digest、Strict/Standard admission の判定が保存前と同じである。HEAD advance 後も旧 immutable manifest を読める。copy 先で corrupt/missing blob がある場合は成功へ昇格せず typed failure のまま残る。

production Undo/History UI、composition-root wiring、`restore_as_copy` 本体の変更は対象外である。既存 `vcs06_restore_matrix` と `tim04_vcs_history_manifest_correlation` は非退行 lane として使い、その Pass を production UI/composition の Pass と主張しない。
