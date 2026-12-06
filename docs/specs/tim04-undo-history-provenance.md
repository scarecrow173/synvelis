---
id: "SPEC-Sv128Tim04UndoHistoryProvenance01"
type: "spec"
status: "approved"
title: "sv128 TIM-04 undo/history provenance metadata foundation"
created: "2026-12-07"
updated: "2026-12-07"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
  depends-on:
    - "docs/designs/tim04-undo-history-plugin-state.md"
    - "docs/specs/tim04-save-path-wiring.md"
    - "docs/specs/tim04-project-switch-reattach.md"
---

# sv128 TIM-04 undo/history provenance metadata foundation

## What Should Be Built

`ProjectController` の undo/redo bookkeeping を、bare `Project` snapshot だけでなく typed な history content provenance を持つ model へ拡張する。各 provenance は、content revision、その content に対応することが分かっている saved revision/head、canonical content digest、plugin-state manifest correlation status を保持する。`ProjectSession` はこの metadata を additive に読めるようにし、app の production save path は save 後の plugin-state capture/publish evidence を provenance へ接続する。

本 slice は metadata foundation である。runtime plugin instance recreation、restore execution、`restore_plugin_state_quiesced` 接続、parameter re-enumeration、Strict/Standard policy surface、wire/API shape、UX、VCS/copy runtime continuity、Project schema、SnapshotEnvelope、Ruviform 変更は対象外である。

## Provenance contract

provenance は in-memory/session の監査 evidence であり、Project serialization、snapshot bytes、VCS immutable bytesへは保存しない。undo/redo は従来どおり content-only であり、live revision は常に前進する。saved state、runtime plugin state、RT activation を巻き戻したことにしない。

`content_revision` は、その content がこの controller lineage で最初に live content になった revision を表す。undo/redoで content が再び live になっても、この値は undo 後の新しい live revisionへ書き換えない。新しい edit が作る content は、それを commit した live revisionを持つ。load後の baseline は envelope revisionを使い、`new_at_revision` は caller が assert した revisionを使う。これらは authoring 事実の推測ではなく、controller が知る baseline である。

saved evidence は `SavedContentState` として revision/head を保持する。save成功時の live revision/headを記録し、undo後の live revisionを capture revisionへ偽装しない。migrationを伴う load では、migrated contentと immutable snapshot bytesが同一でないため、exact saved content relationを主張しない。

## Status vocabulary

manifest correlation statusは次の五値だけを使う。

| status | 意味 |
| --- | --- |
| `unsaved` | この controller lineageで新しく作られ、まだ save evidenceを持たない contentである。 |
| `not_captured` | saved contentだが、complete scanで一致 manifestがなく、save outcomeが capture未実行、quality reject、capture/publish failureのいずれかであることが evidenceとして分かる。 |
| `selected` | project id、saved revision、saved headに一致する schema v1 manifestが一意であり、manifest name/digestを typed evidenceとして持つ。 |
| `ambiguous` | project id、saved revision、saved headに一致する valid manifestが複数あり、この provenance surfaceが要求する一意な content correlationを証明できない。 |
| `unknown` | scan/read/parse failure、correlation metadata不足、malformed/unsupported/corrupt candidate、publish receiptとscanの矛盾、またはそもそも correlation evidence不在で一意性を証明できない。 |

`selected` は manifest correlation の事実だけを表す。project equality、save success、plugin-state exactness、runtime restoration、parameter authority、RT activeを意味しない。`not_captured` は capture qualityや restore可否の評価ではなく、使える published manifestがないという evidenceである。

## Canonical content digest requirement

canonical content digestは同じ project contentから deterministicに再計算できる必要がある。本 slice の digestは whole-project history provenance digestであり、`render_input::canonical_fingerprint` を流用しない。display nameを剥がさず、project identityと persisted authoring contentを含める。`id_watermark` はID予約の派生 watermarkなので固定値へ正規化して除外する。session/runtime stateは `Project` に存在しないため入力に含まれない。

算法は次のとおりである。projectをcloneして `id_watermark=0` とし、非 finite floatを拒否する compact JSON serializerで serializeし、parseした JSON object keyを再帰的に lexicographic orderへ正規化し、再度同じ finite serializerで compact bytesへ serializeして SHA-256を取る。配列順序は contentとして保持する。serialization/canonicalization failureや非 finite floatは digestを捏造せず、typedな `unavailable` evidenceとする。

## Manifest correlation requirement

schema v1では、project id、saved revision、saved headがすべて一致し、object名が bytesの content-derived manifest nameと一致し、parse可能で supported schemaの candidateがちょうど一つであり、save outcome receiptとも矛盾しない場合だけ `selected` とする。複数一致では timestamp、content digest、manifest file name、store enumeration order、ordering key有無で推測せず `ambiguous` とする。

foreign project、wrong revision、wrong headの valid manifestは candidateではない。malformed bytes、unsupported schema、content-derived name mismatch、malformed ordering metadataは、その bytesが candidateでないと証明できないため `unknown` へ倒す。project/revisionが一致しても `project_head` metadataがない candidateも `unknown` とする。scan/read failureや publish receiptと readbackの矛盾を silent successにしない。

slice1 ordering migrationは先にmergeされたため、canonical parser `parse_plugin_state_manifest` と ordering key contractを消費する。ordering keyが利用できる場合でも、capture quality、exactness、runtime restoration、save completion、unique undo/history content correlationの証拠へ格上げしない。複数一致は copy restoreの latest-selectionへ従わず、この provenance surfaceでは `ambiguous` に fail-closedとする。

## Ownership and update timing

history provenance modelと correlation判定の authoritative implementationは `synvelis-project` の controller境界に置く。`ProjectSession` は controller provenanceの additive read surfaceだけを提供し、runtime restoration receiptを合成しない。appは production save pathで capture/publish outcomeと read-only manifest scanを集め、controllerへ渡す配線だけを担う。scanは directoryを作成しない。manifest selection policyをappへ複製しない。

更新規則は次のとおりである。

1. `new` の baselineは `unsaved`、applyで作られた新 revisionは `unsaved`。
2. `new_at_revision` と `load` の baselineは save/correlation evidenceが限られるため、該当する saved evidenceがあっても manifest correlationは `unknown` から始める。
3. `save` 成功は live provenanceの saved revision/headを更新し、manifest correlationを evidence待ちの `unknown` にする。plugin-state capture/publish成功とは読み替えない。
4. appの save pathは project snapshot、ledger/plugin dock sidecar、VCS-facing fileのあとに plugin-state capture/publishを行う既存 orderingを保ち、その outcomeと read-only scan evidenceを live provenanceへ annotationする。capture未実行や quality rejectでも、同一 revision/headの既存 manifest有無を scanで確認する。対象 revision/headが変わっている annotationは適用しない。
5. undo/redoは contentと provenanceを一体に swapする。空 undo/redoは従来どおり `Ok(false)` であり、provenance不在を errorや runtime failureにしない。
6. applyは redo stackを clearし、現在 live contentと provenanceを undo entryへ移す。`history_states()` の item typeと undo oldest-first→redo順は変えない。
7. loadは undo/redo provenanceを resetし、旧 controller/sessionの save provenanceを別 projectへ漏らさない。

## Non-goals

- runtime instance recreation、restore execution、quiescence/atomicity receipt、state re-apply成功の宣言。
- wire command/response shape、`project_info` JSON shape、undo/redo bool戻り値の変更。
- Project schema、SnapshotEnvelope、VCS bytes、plugin-state manifest schema、copy restore selection semantics、render recipe shapeの変更。
- UX/history surface、Gateway/Branch/Adopt integration、real ABI/EXT-L3 evidence。
- crate-root re-export追加。`synvelis_project::controller::history_provenance` 経由の module pathに留める。

## Acceptance mapping

本 slice の acceptance は typed provenance model、canonical digest算法、fail-closed correlation、session additive read surface、app save annotation、focused oracle、canonical lane、evidence記録である。Issue #128 全体の Windows Virtual-first製品受入、実 ABI受入、plugin state continuityの最終 Passを主張しない。
