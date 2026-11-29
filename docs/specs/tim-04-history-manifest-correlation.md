---
id: "SPEC-Tim04HistoryManifestCorrelation01"
type: "spec"
status: "approved"
title: "TIM-04 history manifest correlation"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 history manifest correlation

## What Should Be Built

Issue #128 の TIM-04 partial slice として、restore-as-copy がコピーする plugin-state manifest を、source store の現在 HEAD ではなく、対象 snapshot に相関する immutable manifest から選ぶ。対象は `synvelis-project` の headless semantics と copy restore path に限定する。production Undo/History UI、creative branch semantics、composition-root wiring、real ABI/offline render、GUI/Native Editor は対象外である。

copy される manifest と blob は従来どおり verbatim かつ content-addressed でなければならない。destination は新しい `ProjectId` を持つが、source manifest に記録された owning project identity は書き換えない。manifest bytes を書き換えると content-derived name と immutable copy の意味が崩れるためである。

## Correlation key

manifest selection の owning identity は snapshot identity の `project_id` とする。相関には manifest の `project_revision` と、locator が提供する場合には保存時に記録された `project_head` を使う。`host_runtime_instance` と `graph_generation` は process restart や graph re-publication で変わる volatile runtime fact なので相関に使わない。`descriptor`、`version`、`capability_revision` は PR #711 の stable authored identity として restore admission が検査する対象であり、historical manifest の時間的位置づけを示す鍵ではない。この slice はその境界を変えない。

locator ごとの鍵は次のとおりである。

| locator | 使う鍵 | 扱い |
| --- | --- | --- |
| `Live` | owning `project_id` + `live_revision` に一致する `project_revision` | `project_head` は locator に存在しないため照合しない |
| `Saved` | owning `project_id` + canonical head から導いた revision + 完全一致する `project_head` | head が canonical snapshot 名でなければ stable revision を導けない |
| `Recovery` | owning `project_id` + canonical checkpoint 名から導いた revision | checkpoint は saved HEAD ではないため `project_head` は照合しない。非 canonical 名なら stable revision を導けない |
| `VcsStaged` / `VcsCommitted` | stable project revision/head を導けない | plugin-state copy を推測で行わず unsupported とする |

同一 revision に複数回 plugin state を保存すると、現行 schema には保存順序を一意に決める immutable metadata がない。この場合は最新らしさや mutable HEAD で推測せず、ambiguous failure にする。

## Selection and failure policy

restore は source port が列挙した immutable manifest candidate を検証する。candidate の file name 形式、name と bytes の content-derived digest 対応、JSON parse、schema version を確認する。いずれかが不正なら restore を成功にしない。`project_id` が source snapshot と異なる manifest は相関対象から外し、一致候補がなければ失敗とする。`project_revision` または必要な `project_head` が一致しない manifest も成功理由にしない。

候補が 0 件、相関候補が 0 件、複数候補で一意に決まらない場合、または locator から stable revision/head を導けない場合は、copy を degrade して Complete のように見せず、typed failure にする。この slice では plugin state を持つ project の copy が state なしで Complete になる receipt を新設しない。manifest/blob copy は fail-closed であり、referenced blob の missing/corrupt も従来どおり publish 前の失敗である。

対象 snapshot が現在 HEAD と一致するときは、従来どおり HEAD manifest が選ばれてよい。ただしそれは mutable HEAD を信用した結果ではなく、その manifest が correlation key を満たした結果でなければならない。mutable HEAD の位置だけを根拠に historical snapshot へ新しい state を写してはならない。

## Compatibility and non-goals

既存の `head_manifest`/`save_manifest`/Standard restore API、`PluginStateManifest` schema version、Project schema、canonical render recipe shape、RT callback/state-save filesystem IO は変更しない。plugin-state quality（Coordinated/Quiescent/BestEffort/Unsupported）の意味と保存済み quality も変更しない。

本 spec は Issue #128 全体の受入を主張しない。Undo/History/Copy Restore の品質維持に必要な headless seam と oracle を示す slice であり、production Undo/History UI、VCS creative branch/Adopt/GC、real plugin ABI、offline render、AudioLens cross-gate、最終 3OS acceptance は後続の残件である。
