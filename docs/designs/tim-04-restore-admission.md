---
id: "DESIGN-Tim04RestoreAdmission01"
type: "design"
status: "approved"
title: "TIM-04 restore admission design"
created: "2026-11-29"
updated: "2026-11-29"
owners: ["scarecrow173"]
relations:
  source:
    - "https://github.com/scarecrow173/synvelis/issues/128"
---

# TIM-04 restore admission design

## 責務境界

restore admission の authoritative implementation は `synvelis-project` の `PluginStateSession` に置く。player、render、app 側へ同じ判定を複製しない。`PluginStatePort` は live binding identity と state hook への非 RT seam を提供し、store は content-addressed bytes の persistence を担う。session はこの2つの境界情報を突合し、plugin mutation を開始してよいかを決める。

## Public API と data shape

`PluginStateSession::restore_with_policy(request, policy)` を追加し、既存 `restore` は `StateQualityPolicy::Standard` で委譲する。新しい入力フィールドを `PluginStateRestoreRequest` に追加しないため、既存 caller の struct literal は変わらない。

identity rejection は receipt 上で成功・通常の port failure と区別できる必要がある。そこで `PluginStateRestoreOutcome::NeedsRebind { reason }` を追加し、理由を `PluginStateRebindReason` の closed set で表す。理由は missing captured binding、removed processor、unresolved project binding、absent live binding、descriptor/version/capability mismatch に限定する。

`Strict` の session failure は `PluginStateError::RestoreAdmissionRejected { summary, failures }` とする。`failures` は quality、coverage、duplicate、count、identity の原因を typed enum で保持し、呼び出し側が表示文字列ではなく型で分岐できるようにする。

## Strict preflight

Strict restore は manifest parse と schema version 確認の後、per-record loop に入る前に preflight を実行する。aggregate quality/coverage rule は既存 `PluginStateQualitySummary::exact_eligible_for_processors` を使い、詳細な rejection evidence を record 単位で収集する。ただし count equality は uniqueness を意味しないため、duplicate scan、distinct processor coverage、live processor count の比較を独立に行う。

preflight は `PluginStatePort::describe` を読むが `restore` を呼ばない。1件でも rejection がある場合は session error で返り、blob read や plugin mutation を開始しない。これは admission failure に限定された atomicity であり、admission 後の blob corruption や port failure まで全件 atomic にする意味ではない。

## Identity admission ordering

Captured record だけを identity admission の対象にする。Unsupported/Failed record は restore bytes を持たず、従来どおり `Unsupported`/`NotCaptured` である。

identity check は次の順で最初の rejection を返す。missing captured binding、removed processor、unresolved project binding、absent live binding、descriptor mismatch、version mismatch、capability revision mismatch。project binding と live binding の両方を capture 時 identity と比較するため、片方だけが一致しても restore を許可しない。`host_runtime_instance` と `graph_generation` は比較しない。

Standard では admission rejection を record outcome として返し、他 record の conditional restore を続ける。Strict では同じ判定を preflight に集約し、session error に昇格させる。判定関数は session 内の1箇所に置く。

## 設計上の残件

`PluginStateRestoreReceipt` に policy field は追加しない。caller が指定した policy は入力であり、既存 receipt shape を変えずに済む。manifest schema も変えないため、古い manifest は binding evidence がある限り同じ形式で読める。binding evidence がない Captured record は fail-closed に `NeedsRebind` となる。
